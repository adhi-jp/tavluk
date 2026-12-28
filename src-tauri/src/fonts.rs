use serde::Serialize;
use std::collections::BTreeMap;
use windows::{
    Win32::{
        Globalization::{GetUserDefaultUILanguage, LCIDToLocaleName},
        Graphics::DirectWrite::{
            DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_WEIGHT_NORMAL, DWriteCreateFactory, IDWriteFactory, IDWriteFont1,
            IDWriteFontFamily, IDWriteLocalizedStrings,
        },
    },
    core::{BOOL, HSTRING, Interface, Result},
};

#[derive(Serialize, Debug, Clone)]
pub struct Font {
    pub name: String,
    /// The name in the display language of Windows, if it is another one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub local: Option<String>,
    pub mono: bool,
}

fn display_language() -> HSTRING {
    // Longer than any name of a locale.
    let mut name = [0; 85];
    // Both calls only read the settings of the user and fill the buffer.
    let length =
        unsafe { LCIDToLocaleName(GetUserDefaultUILanguage().into(), Some(&mut name), 0) } as usize;
    HSTRING::from_wide(&name[..length.saturating_sub(1)])
}

fn text(names: &IDWriteLocalizedStrings, index: u32) -> Result<String> {
    // The buffer has room for the text and the zero behind it.
    unsafe {
        let mut text = vec![0; names.GetStringLength(index)? as usize + 1];
        names.GetString(index, &mut text)?;
        text.pop();
        Ok(String::from_utf16_lossy(&text))
    }
}

fn named(names: &IDWriteLocalizedStrings, locale: &HSTRING) -> Result<Option<String>> {
    let mut index = 0;
    let mut exists = BOOL::default();
    unsafe { names.FindLocaleName(locale, &mut index, &mut exists)? };
    exists.as_bool().then(|| text(names, index)).transpose()
}

fn font(family: &IDWriteFontFamily, language: &HSTRING) -> Result<Font> {
    // The collection keeps the family alive for all of these calls.
    let (names, regular) = unsafe {
        let regular = family.GetFirstMatchingFont(
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            DWRITE_FONT_STYLE_NORMAL,
        )?;
        (family.GetFamilyNames()?, regular.cast::<IDWriteFont1>()?)
    };
    let name = match named(&names, &HSTRING::from("en-us"))? {
        Some(name) => name,
        None => text(&names, 0)?,
    };
    Ok(Font {
        local: named(&names, language)?.filter(|local| *local != name),
        mono: unsafe { regular.IsMonospacedFont() }.as_bool(),
        name,
    })
}

pub fn installed_fonts() -> Result<Vec<Font>> {
    let language = display_language();
    let mut collection = None;
    let families = unsafe {
        let factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
        factory.GetSystemFontCollection(&mut collection, false)?;
        collection.ok_or_else(windows::core::Error::empty)?
    };
    let fonts: BTreeMap<_, _> = (0..unsafe { families.GetFontFamilyCount() })
        .filter_map(|index| font(&unsafe { families.GetFontFamily(index) }.ok()?, &language).ok())
        .map(|font| (font.name.to_lowercase(), font))
        .collect();
    Ok(fonts.into_values().collect())
}

#[cfg(test)]
mod test_data {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/strings.rs"
    ));
}

#[test]
fn the_fonts_of_windows_are_listed_with_their_width() {
    static STRINGS: test_data::Strings = test_data::Strings::new(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/unit-fonts.json"
    )));
    let fonts = installed_fonts().unwrap();
    let mono = |name: &str| fonts.iter().find(|font| font.name == name).unwrap().mono;
    assert!(mono(STRINGS.get("monospaced_font")));
    assert!(!mono(STRINGS.get("proportional_font")));
}
