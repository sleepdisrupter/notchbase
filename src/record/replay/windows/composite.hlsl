// Rotate and scale the DXGI desktop, and composite its separate pointer into the encoded picture.
Texture2D<float4> desktop : register(t0);
Texture2D<uint4> pointer_shape : register(t1);
RWTexture2D<float4> picture : register(u0);

cbuffer Geometry : register(b0) {
    uint2 raw_size;
    uint2 display_size;
    uint2 picture_size;
    int2 pointer_at;
    int2 pointer_size;
    uint rotation;
    uint pointer_kind;
};

[numthreads(16, 16, 1)]
void main(uint3 thread : SV_DispatchThreadID) {
    if (any(thread.xy >= picture_size)) return;

    int2 point = int2(min((thread.xy * display_size + display_size / 2) / picture_size, display_size - 1));
    int2 raw = point;
    if (rotation == 2) raw = int2(point.y, raw_size.y - 1 - point.x);
    if (rotation == 3) raw = int2(raw_size - 1) - point;
    if (rotation == 4) raw = int2(raw_size.x - 1 - point.y, point.x);
    float3 color = desktop.Load(int3(raw, 0)).rgb;

    int2 cursor = point - pointer_at;
    if (pointer_kind != 0 && all(cursor >= 0) && all(cursor < pointer_size)) {
        uint4 pixel = pointer_shape.Load(int3(cursor, 0));
        if (pointer_kind == 1) {
            color = lerp(color, float3(pixel.rgb) / 255.0, pixel.a / 255.0);
        } else if (pointer_kind == 2) {
            color = float3((uint3(round(color * 255.0)) & pixel.a) ^ pixel.rgb) / 255.0;
        } else {
            uint3 rgb = pixel.a == 0 ? pixel.rgb : (uint3(round(color * 255.0)) ^ pixel.rgb);
            color = float3(rgb) / 255.0;
        }
    }
    picture[thread.xy] = float4(color, 1);
}
