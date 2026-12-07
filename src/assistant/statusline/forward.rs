//! The forwarder's one run: read the input once, hand its numbers to the app, then run the chained command.

use std::io::{Read, Write};
use std::path::Path;

use serde_json::Value;

use super::{chain, saved};
use crate::assistant::call;

/// How much input is read into memory. Claude Code sends a few kilobytes, so a larger input isn't a status-line input;
/// it goes to the chained command whole and isn't forwarded.
const HEAD: u64 = 1024 * 1024;

/// Returns the exit status: the chained command's, and 0 when there is none, whatever happened to the forwarding.
pub(super) fn run(input: impl Read + Send + 'static, out: &mut impl Write, dir: Option<&Path>) -> i32 {
    let mut input = input;
    let mut head = Vec::new();
    // A read that fails midway still leaves what arrived, which is as much as anyone could use.
    let _ = (&mut input).take(HEAD).read_to_end(&mut head);
    let Some(dir) = dir else { return 0 };
    if let Some(numbers) = numbers_in(&head) {
        let _ = call::push_statusline(dir, numbers);
    }
    match saved::chained(dir) {
        Some(command) => chain::run(&command, head, input, out),
        None => 0,
    }
}

/// What to forward of the input: its `rate_limits`, when it is a whole JSON document that has any.
fn numbers_in(input: &[u8]) -> Option<Value> {
    if input.len() as u64 >= HEAD {
        return None;
    }
    super::sanitize(&serde_json::from_slice(input).ok()?)
}
