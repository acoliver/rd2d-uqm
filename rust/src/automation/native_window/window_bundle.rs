//! Checks a window receipt against its retained screenshots.

use super::files::read_relative_regular_nofollow_bounded;
use super::proof::validate_native_window_receipt;
use super::retained::validate_retained_input;
use super::{
    NativeInventoryLimits, NativeRetainedInput, NativeScreenshot, NativeScreenshotStage,
    NativeWindowProofError, NativeWindowReceipt,
};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Component, Path};

pub fn validate_native_window_bundle(
    root: &Path,
    receipt: &NativeWindowReceipt,
    inventory_limits: NativeInventoryLimits,
) -> Result<(), NativeWindowProofError> {
    validate_native_window_receipt(receipt)?;
    let root_metadata = fs::symlink_metadata(root).map_err(|_| NativeWindowProofError::Receipt)?;
    if root_metadata.file_type().is_symlink() || !root_metadata.is_dir() {
        return Err(NativeWindowProofError::Receipt);
    }
    for screenshot in &receipt.screenshots {
        let bytes = read_screenshot(root, screenshot, inventory_limits)?;
        check_png_dimensions(screenshot, &bytes)?;
        validate_script_capture_change(
            root,
            receipt,
            screenshot,
            &bytes,
            inventory_limits.member_bytes,
        )?;
    }
    for screenshot in &receipt.screenshots {
        check_derived_from_os_capture(root, screenshot, inventory_limits)?;
    }
    Ok(())
}

fn read_screenshot(
    root: &Path,
    screenshot: &NativeScreenshot,
    inventory_limits: NativeInventoryLimits,
) -> Result<Vec<u8>, NativeWindowProofError> {
    let relative = Path::new(&screenshot.relative_path);
    let mut current = root.to_path_buf();
    let component_count = relative.components().count();
    for (position, component) in relative.components().enumerate() {
        let Component::Normal(name) = component else {
            return Err(NativeWindowProofError::ScreenshotIdentity);
        };
        current.push(name);
        let metadata = fs::symlink_metadata(&current)
            .map_err(|_| NativeWindowProofError::ScreenshotIdentity)?;
        if metadata.file_type().is_symlink()
            || (position + 1 == component_count && !metadata.is_file())
            || (position + 1 < component_count && !metadata.is_dir())
        {
            return Err(NativeWindowProofError::ScreenshotIdentity);
        }
    }
    if screenshot.byte_length > inventory_limits.member_bytes {
        return Err(NativeWindowProofError::ScreenshotIdentity);
    }
    let bytes = read_relative_regular_nofollow_bounded(root, relative, screenshot.byte_length)
        .map_err(|_| NativeWindowProofError::ScreenshotIdentity)?;
    if bytes.len() as u64 != screenshot.byte_length
        || format!("{:x}", Sha256::digest(&bytes)) != screenshot.sha256
    {
        return Err(NativeWindowProofError::ScreenshotIdentity);
    }
    Ok(bytes)
}

fn check_png_dimensions(
    screenshot: &NativeScreenshot,
    bytes: &[u8],
) -> Result<(), NativeWindowProofError> {
    use image::ImageDecoder as _;

    let decoder = image::codecs::png::PngDecoder::new(std::io::Cursor::new(bytes))
        .map_err(|_| NativeWindowProofError::ScreenshotIdentity)?;
    let (width, height) = decoder.dimensions();
    let expected = screenshot.binding.client_bounds;
    let maximum_decoded_bytes = u64::from(expected.width)
        .checked_mul(u64::from(expected.height))
        .and_then(|pixels| pixels.checked_mul(4))
        .ok_or(NativeWindowProofError::ScreenshotIdentity)?;
    if width != expected.width
        || height != expected.height
        || decoder.total_bytes() > maximum_decoded_bytes
    {
        return Err(NativeWindowProofError::ScreenshotIdentity);
    }
    image::DynamicImage::from_decoder(decoder)
        .map_err(|_| NativeWindowProofError::ScreenshotIdentity)?;
    Ok(())
}

fn check_derived_from_os_capture(
    root: &Path,
    screenshot: &NativeScreenshot,
    inventory_limits: NativeInventoryLimits,
) -> Result<(), NativeWindowProofError> {
    let raw = validate_retained_input(
        root,
        &screenshot.original_os_capture,
        inventory_limits.member_bytes,
    )
    .map_err(|_| NativeWindowProofError::ScreenshotIdentity)?;
    let derived = super::super::native_capture::normalize_native_capture(
        &raw,
        screenshot.binding.os_bounds,
        screenshot.binding.client_bounds,
        inventory_limits.member_bytes,
    )
    .map_err(|_| NativeWindowProofError::ScreenshotIdentity)?;
    if derived.len() as u64 != screenshot.byte_length
        || format!("{:x}", Sha256::digest(&derived)) != screenshot.sha256
    {
        return Err(NativeWindowProofError::ScreenshotIdentity);
    }
    Ok(())
}

fn validate_script_capture_change(
    root: &Path,
    receipt: &NativeWindowReceipt,
    screenshot: &NativeScreenshot,
    bytes: &[u8],
    limit: u64,
) -> Result<(), NativeWindowProofError> {
    let previous_stage = match screenshot.stage {
        NativeScreenshotStage::Stable => return Ok(()),
        NativeScreenshotStage::Playable => NativeScreenshotStage::Stable,
        NativeScreenshotStage::Checkpoint { action_index } => {
            let plan = receipt
                .checkpoint_plan
                .as_ref()
                .ok_or(NativeWindowProofError::Receipt)?;
            let Some(previous) = plan
                .previous_capture_for_change(action_index)
                .map_err(|_| NativeWindowProofError::Receipt)?
            else {
                return Ok(());
            };
            NativeScreenshotStage::Checkpoint {
                action_index: previous,
            }
        }
    };
    let previous = receipt
        .screenshots
        .iter()
        .find(|shot| shot.stage == previous_stage)
        .ok_or(NativeWindowProofError::ScreenshotStage)?;
    let previous = validate_retained_input(
        root,
        &NativeRetainedInput {
            relative_path: previous.relative_path.clone(),
            byte_length: previous.byte_length,
            sha256: previous.sha256.clone(),
        },
        limit,
    )?;
    if screenshot.stage == NativeScreenshotStage::Playable {
        super::super::native_capture::validate_playable_screenshot_difference(&previous, bytes)
    } else {
        super::super::native_capture_change::validate_change(&previous, bytes, limit)
    }
    .map_err(|_| NativeWindowProofError::ScreenshotStage)
}
