//! Desktop pixels stay on the GPU. Only the small pointer bitmap is uploaded from system memory.

use std::mem::ManuallyDrop;

use windows::Win32::Foundation::{E_FAIL, E_INVALIDARG, RECT};
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::ID3DInclude;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::{
    DXGI_OUTDUPL_POINTER_SHAPE_INFO, DXGI_OUTDUPL_POINTER_SHAPE_TYPE_COLOR,
    DXGI_OUTDUPL_POINTER_SHAPE_TYPE_MASKED_COLOR, DXGI_OUTDUPL_POINTER_SHAPE_TYPE_MONOCHROME,
};
use windows::core::{Error, Interface, PCSTR, Result, s};

const SHADER: &str = include_str!("composite.hlsl");

#[derive(Default)]
pub(super) struct Pointer {
    pub drawable: Option<ID3D11ShaderResourceView>,
    pub at: [i32; 2],
    pub visible: bool,
    size: [u32; 2],
    kind: u32,
}

impl Pointer {
    pub fn upload(&mut self, device: &ID3D11Device, shape: DXGI_OUTDUPL_POINTER_SHAPE_INFO, data: &[u8]) -> Result<()> {
        let (w, h, pitch) = (shape.Width as usize, shape.Height as usize, shape.Pitch as usize);
        let mono = shape.Type == DXGI_OUTDUPL_POINTER_SHAPE_TYPE_MONOCHROME.0 as u32;
        let rows = if mono { h / 2 } else { h };
        if !(1..=512).contains(&w)
            || !(1..=512).contains(&rows)
            || (mono && !h.is_multiple_of(2))
            || pitch < if mono { w.div_ceil(8) } else { w * 4 }
            || pitch.saturating_mul(h) > data.len()
        {
            return Err(Error::new(E_INVALIDARG, "invalid DXGI pointer shape"));
        }
        let mut rgba = Vec::with_capacity(w * rows * 4);
        for y in 0..rows {
            let source = &data[y * pitch..][..pitch];
            for x in 0..w {
                if mono {
                    let xor = data[(y + rows) * pitch + x / 8];
                    let bit = 128 >> (x % 8);
                    let value = if xor & bit != 0 { 255 } else { 0 };
                    let mask = if source[x / 8] & bit != 0 { 255 } else { 0 };
                    rgba.extend([value, value, value, mask]);
                } else {
                    let [b, g, r, a] = source[x * 4..][..4].try_into().expect("four pointer channels");
                    rgba.extend([r, g, b, a]);
                }
            }
        }
        self.kind = if mono {
            2
        } else if shape.Type == DXGI_OUTDUPL_POINTER_SHAPE_TYPE_COLOR.0 as u32 {
            1
        } else if shape.Type == DXGI_OUTDUPL_POINTER_SHAPE_TYPE_MASKED_COLOR.0 as u32 {
            3
        } else {
            return Err(Error::new(E_INVALIDARG, "unknown DXGI pointer format"));
        };
        self.size = [w as u32, rows as u32];
        let data =
            D3D11_SUBRESOURCE_DATA { pSysMem: rgba.as_ptr().cast(), SysMemPitch: w as u32 * 4, SysMemSlicePitch: 0 };
        let shape = texture(device, self.size, DXGI_FORMAT_R8G8B8A8_UINT, D3D11_BIND_SHADER_RESOURCE, Some(&data))?;
        self.drawable = Some(shader_view(device, &shape)?);
        Ok(())
    }
}

pub(super) struct Video {
    pub device: ID3D11Device,
    context: ID3D11DeviceContext,
    video_device: ID3D11VideoDevice,
    video_context: ID3D11VideoContext1,
    converter: ID3D11VideoProcessor,
    enumeration: ID3D11VideoProcessorEnumerator,
    rgb_input: ID3D11VideoProcessorInputView,
    rgb_output: ID3D11UnorderedAccessView,
    source: ID3D11Texture2D,
    source_view: ID3D11ShaderResourceView,
    shader: ID3D11ComputeShader,
    constants: ID3D11Buffer,
    raw_size: [u32; 2],
    display_size: [u32; 2],
    picture_size: [u32; 2],
    rotation: DXGI_MODE_ROTATION,
}

impl Video {
    pub fn open(
        device: ID3D11Device,
        context: ID3D11DeviceContext,
        display_size: [u32; 2],
        size: [u16; 2],
        rotation: DXGI_MODE_ROTATION,
    ) -> Result<Self> {
        let picture_size = size.map(u32::from);
        let [w, h] = picture_size;
        let raw_size = match rotation {
            DXGI_MODE_ROTATION_ROTATE90 | DXGI_MODE_ROTATION_ROTATE270 => [display_size[1], display_size[0]],
            _ => display_size,
        };
        let flags = D3D11_BIND_SHADER_RESOURCE;
        let source = texture(&device, raw_size, DXGI_FORMAT_B8G8R8A8_UNORM, flags, None)?;
        let source_view = shader_view(&device, &source)?;
        let rgb = texture(&device, picture_size, DXGI_FORMAT_R8G8B8A8_UNORM, D3D11_BIND_UNORDERED_ACCESS, None)?;
        let mut rgb_output = None;
        unsafe { device.CreateUnorderedAccessView(&rgb, None, Some(&mut rgb_output))? };
        let rgb_output = provided(rgb_output)?;

        let video_device: ID3D11VideoDevice = device.cast()?;
        let video_context: ID3D11VideoContext1 = context.cast()?;
        let enumeration = unsafe {
            video_device.CreateVideoProcessorEnumerator(&D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
                InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
                InputFrameRate: DXGI_RATIONAL { Numerator: 30, Denominator: 1 },
                InputWidth: w,
                InputHeight: h,
                OutputFrameRate: DXGI_RATIONAL { Numerator: 30, Denominator: 1 },
                OutputWidth: w,
                OutputHeight: h,
                Usage: D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
            })?
        };
        let converter = unsafe { video_device.CreateVideoProcessor(&enumeration, 0)? };
        let rect = RECT { left: 0, top: 0, right: w as i32, bottom: h as i32 };
        unsafe {
            video_context.VideoProcessorSetStreamAutoProcessingMode(&converter, 0, false);
            video_context.VideoProcessorSetStreamFrameFormat(&converter, 0, D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE);
            video_context.VideoProcessorSetStreamSourceRect(&converter, 0, true, Some(&rect));
            video_context.VideoProcessorSetStreamDestRect(&converter, 0, true, Some(&rect));
            video_context.VideoProcessorSetOutputTargetRect(&converter, true, Some(&rect));
            video_context.VideoProcessorSetStreamColorSpace1(&converter, 0, DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709);
            video_context.VideoProcessorSetOutputColorSpace1(&converter, DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709);
        }
        let mut rgb_input = None;
        let input = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
            ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
            ..Default::default()
        };
        unsafe { video_device.CreateVideoProcessorInputView(&rgb, &enumeration, &input, Some(&mut rgb_input))? };
        let rgb_input = provided(rgb_input)?;
        let shader = shader(&device)?;
        let mut constants = None;
        unsafe {
            device.CreateBuffer(
                &D3D11_BUFFER_DESC {
                    ByteWidth: 48,
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut constants),
            )?;
        }
        Ok(Self {
            device,
            context,
            video_device,
            video_context,
            converter,
            enumeration,
            rgb_input,
            rgb_output,
            source,
            source_view,
            shader,
            constants: provided(constants)?,
            raw_size,
            display_size,
            picture_size,
            rotation,
        })
    }

    pub fn copy_desktop(&self, surface: &ID3D11Texture2D) -> Result<()> {
        let mut descriptor = D3D11_TEXTURE2D_DESC::default();
        unsafe { surface.GetDesc(&mut descriptor) };
        if [descriptor.Width, descriptor.Height] != self.raw_size || descriptor.Format != DXGI_FORMAT_B8G8R8A8_UNORM {
            return Err(Error::new(E_INVALIDARG, "Replay display format changed"));
        }
        unsafe { self.context.CopyResource(&self.source, surface) };
        Ok(())
    }

    pub fn composite(&self, pointer: &Pointer) {
        let [w, h] = self.picture_size;
        let [x, y] = pointer.at;
        let [pw, ph] = pointer.size;
        let mut geometry = [0; 12];
        geometry[..2].copy_from_slice(&self.raw_size);
        geometry[2..4].copy_from_slice(&self.display_size);
        geometry[4..].copy_from_slice(&[
            w,
            h,
            x as u32,
            y as u32,
            pw,
            ph,
            self.rotation.0 as u32,
            if pointer.visible { pointer.kind } else { 0 },
        ]);
        unsafe {
            self.context.UpdateSubresource(&self.constants, 0, None, geometry.as_ptr().cast(), 0, 0);
            self.context.CSSetShader(&self.shader, None);
            self.context.CSSetConstantBuffers(0, Some(&[Some(self.constants.clone())]));
            self.context.CSSetShaderResources(0, Some(&[Some(self.source_view.clone()), pointer.drawable.clone()]));
            self.context.CSSetUnorderedAccessViews(0, 1, Some(&Some(self.rgb_output.clone())), None);
            self.context.Dispatch(w.div_ceil(16), h.div_ceil(16), 1);
            self.context.CSSetUnorderedAccessViews(0, 1, Some(&None), None);
            self.context.CSSetShaderResources(0, Some(&[None, None]));
        }
    }

    pub fn nv12(&self) -> Result<ID3D11Texture2D> {
        let texture = texture(&self.device, self.picture_size, DXGI_FORMAT_NV12, D3D11_BIND_RENDER_TARGET, None)?;
        let mut output = None;
        let desc = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
            ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
            ..Default::default()
        };
        unsafe {
            self.video_device.CreateVideoProcessorOutputView(&texture, &self.enumeration, &desc, Some(&mut output))?
        };
        let mut stream = D3D11_VIDEO_PROCESSOR_STREAM {
            Enable: true.into(),
            pInputSurface: ManuallyDrop::new(Some(self.rgb_input.clone())),
            ..Default::default()
        };
        let result = unsafe {
            self.video_context.VideoProcessorBlt(&self.converter, &provided(output)?, 0, std::slice::from_ref(&stream))
        };
        unsafe { ManuallyDrop::drop(&mut stream.pInputSurface) };
        result?;
        Ok(texture)
    }
}

fn shader(device: &ID3D11Device) -> Result<ID3D11ComputeShader> {
    let mut bytecode = None;
    unsafe {
        D3DCompile(
            SHADER.as_ptr().cast(),
            SHADER.len(),
            PCSTR::null(),
            None,
            None::<&ID3DInclude>,
            s!("main"),
            s!("cs_5_0"),
            0,
            0,
            &mut bytecode,
            None,
        )?;
    }
    let code = provided(bytecode)?;
    let bytes = unsafe { std::slice::from_raw_parts(code.GetBufferPointer().cast::<u8>(), code.GetBufferSize()) };
    let mut output = None;
    unsafe { device.CreateComputeShader(bytes, None::<&ID3D11ClassLinkage>, Some(&mut output))? };
    provided(output)
}

fn texture(
    device: &ID3D11Device,
    [width, height]: [u32; 2],
    format: DXGI_FORMAT,
    flags: D3D11_BIND_FLAG,
    data: Option<&D3D11_SUBRESOURCE_DATA>,
) -> Result<ID3D11Texture2D> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: flags.0 as u32,
        ..Default::default()
    };
    let mut texture = None;
    unsafe { device.CreateTexture2D(&desc, data.map(std::ptr::from_ref), Some(&mut texture))? };
    provided(texture)
}

fn shader_view(device: &ID3D11Device, texture: &ID3D11Texture2D) -> Result<ID3D11ShaderResourceView> {
    let mut view = None;
    unsafe { device.CreateShaderResourceView(texture, None, Some(&mut view))? };
    provided(view)
}

pub(super) fn provided<T>(value: Option<T>) -> Result<T> {
    value.ok_or_else(|| Error::new(E_FAIL, "Windows did not provide a replay resource"))
}
