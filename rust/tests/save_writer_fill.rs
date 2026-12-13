#![forbid(unsafe_code)]
use std::error::Error;

use uqm_rust::savegame::{decode_save, encode_save};

const SAVE: &[u8] = include_bytes!("fixtures/savegame/legacy-save.00");

#[test]
fn general_codec_preserves_distinct_element_amounts() -> Result<(), Box<dyn Error>> {
    let mut save = decode_save(SAVE)?;
    save.summary.sis.element_amounts = [0, 1, 2, 3, 4, 5, 6, u16::MAX];
    assert_eq!(decode_save(&encode_save(&save)?)?, save);
    Ok(())
}
