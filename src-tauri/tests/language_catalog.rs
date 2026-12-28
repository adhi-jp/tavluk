#[path = "../build_support/language.rs"]
mod language;

use serde_json::Value;

const EN: &str = include_str!("../i18n/en.json");
const JA: &str = include_str!("../i18n/ja.json");
const VALIDATION: &str = include_str!("fixtures/language/catalog-validation.json");

#[test]
fn catalog_validation_rejects_invalid_entries() {
    let cases: Value = serde_json::from_str(VALIDATION).unwrap();
    for case in cases["invalid"].as_array().unwrap() {
        let mut ja: Value = serde_json::from_str(JA).unwrap();
        let group = case["group"].as_str().unwrap();
        let key = case["key"].as_str().unwrap();
        let messages = ja[group].as_object_mut().unwrap();
        if let Some(value) = case.get("value") {
            messages.insert(key.into(), value.clone());
        } else {
            messages.remove(key).unwrap();
        }

        let error = language::generate(EN, &ja.to_string()).unwrap_err();
        assert_eq!(error, case["expected"].as_str().unwrap());
    }
}

#[test]
fn catalog_validation_rejects_duplicate_json_members() {
    let fixture: Value = serde_json::from_str(VALIDATION).unwrap();
    let name = fixture["duplicate_name"].as_str().unwrap();
    let original = JA.trim_start().strip_prefix('{').unwrap();
    let duplicate = format!("{{{name:?}:{{}},{original}");
    let error = language::generate(EN, &duplicate).unwrap_err();
    assert!(error.contains(fixture["duplicate_error_fragment"].as_str().unwrap()));
}

#[test]
fn catalog_generation_preserves_escaped_braces_and_named_arguments() {
    let cases: Value = serde_json::from_str(VALIDATION).unwrap();
    for case in cases["escaped"].as_array().unwrap() {
        let mut ja: Value = serde_json::from_str(JA).unwrap();
        let group = case["group"].as_str().unwrap();
        let key = case["key"].as_str().unwrap();
        ja[group][key] = case["value"].clone();

        let output = language::generate(EN, &ja.to_string()).unwrap();
        assert!(output.contains(case["generated"].as_str().unwrap()));
    }
}
