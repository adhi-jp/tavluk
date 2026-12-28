use serde::de::{self, Deserialize, Deserializer, MapAccess, Visitor};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::{self, Write},
    marker::PhantomData,
};

pub(crate) type Key = (&'static str, &'static str);
pub(crate) type Schema = BTreeMap<&'static str, BTreeMap<&'static str, BTreeSet<&'static str>>>;

struct Enum {
    visibility: &'static str,
    name: &'static str,
    keys: &'static [Key],
}

pub(crate) struct Formatted {
    pub(crate) key: Key,
    pub(crate) arguments: &'static [(&'static str, &'static str)],
}

macro_rules! define_messages {
    (
        $(
            $visibility:vis enum $name:ident {
                $( $feature:ident { $( $variant:ident ),+ $(,)? } )+
            }
        )+
        ; formatted {
            $(
                $group:ident {
                    $( fn $function:ident($($arg:ident: $ty:ty),+); )+
                }
            )+
        }
    ) => {
        const ENUMS: &[Enum] = &[
            $(
                Enum {
                    visibility: stringify!($visibility),
                    name: stringify!($name),
                    keys: &[$($( (stringify!($feature), stringify!($variant)), )+)+],
                },
            )+
        ];
        const FORMATTED: &[Formatted] = &[
            $(
                $(
                    Formatted {
                        key: (stringify!($group), stringify!($function)),
                        arguments: &[$( (stringify!($arg), stringify!($ty)), )+],
                    },
                )+
            )+
        ];
    };
}

include!("language_schema.rs");

struct UniqueMap<T>(BTreeMap<String, T>);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for UniqueMap<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct UniqueKeys<T>(PhantomData<T>);

        impl<'de, T: Deserialize<'de>> Visitor<'de> for UniqueKeys<T> {
            type Value = UniqueMap<T>;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str(include_str!("../i18n/build/expecting_unique_keys.txt"))
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut values = BTreeMap::new();
                while let Some((key, value)) = map.next_entry::<String, T>()? {
                    if values.contains_key(&key) {
                        return Err(de::Error::custom(format!(
                            include_str!("../i18n/build/duplicate_key.txt"),
                            key = key
                        )));
                    }
                    values.insert(key, value);
                }
                Ok(UniqueMap(values))
            }
        }

        deserializer.deserialize_map(UniqueKeys(PhantomData))
    }
}

fn parse(template: &str) -> Result<(BTreeSet<&str>, String), &'static str> {
    // Machine-readable diagnostic tags used in catalog validation.
    const BRACE: &str = "brace";
    const PLACEHOLDER: &str = "placeholder";
    let mut arguments = BTreeSet::new();
    let mut literal = String::with_capacity(template.len());
    let mut remaining = template;
    while let Some(index) = remaining.find(['{', '}']) {
        let (before, braces) = remaining.split_at(index);
        literal.push_str(before);
        if let Some(after) = braces.strip_prefix("{{") {
            literal.push('{');
            remaining = after;
        } else if let Some(after) = braces.strip_prefix("}}") {
            literal.push('}');
            remaining = after;
        } else if let Some(after) = braces.strip_prefix('{') {
            let (name, after) = after.split_once('}').ok_or(BRACE)?;
            let mut chars = name.bytes();
            if !chars
                .next()
                .is_some_and(|ch| ch.is_ascii_alphabetic() || ch == b'_')
                || !chars.all(|ch| ch.is_ascii_alphanumeric() || ch == b'_')
            {
                return Err(PLACEHOLDER);
            }
            arguments.insert(name);
            remaining = after;
        } else {
            return Err(BRACE);
        }
    }
    literal.push_str(remaining);
    Ok((arguments, literal))
}

pub(crate) fn schema_for(keys: impl IntoIterator<Item = Key>, formatted: &[Formatted]) -> Schema {
    let mut schema = Schema::new();
    for (group, key) in keys {
        let previous = schema
            .entry(group)
            .or_default()
            .insert(key, BTreeSet::new());
        assert!(
            previous.is_none(),
            include_str!("../i18n/build/duplicate_schema_key.txt"),
            group = group,
            key = key
        );
    }
    for definition in formatted {
        let (group, key) = definition.key;
        let signature = definition.arguments.iter().map(|&(name, _)| name).collect();
        let previous = schema.entry(group).or_default().insert(key, signature);
        assert!(
            previous.is_none(),
            include_str!("../i18n/build/duplicate_schema_key.txt"),
            group = group,
            key = key
        );
    }
    schema
}

pub(crate) fn validate(
    locale: &str,
    source: &str,
    schema: &Schema,
) -> Result<BTreeMap<Key, String>, String> {
    let UniqueMap(catalog) = serde_json::from_str::<UniqueMap<UniqueMap<String>>>(source)
        .map_err(|err| format!("{locale} [json] {err}"))?;

    for (group, UniqueMap(messages)) in &catalog {
        let keys = schema
            .get(group.as_str())
            .ok_or_else(|| format!("{locale}/{group} [extra]"))?;
        for key in messages.keys() {
            if !keys.contains_key(key.as_str()) {
                return Err(format!("{locale}/{group}/{key} [extra]"));
            }
        }
    }

    let mut validated = BTreeMap::new();
    for (&group, keys) in schema {
        let messages = catalog
            .get(group)
            .ok_or_else(|| format!("{locale}/{group} [missing]"))?;
        for (&key, expected) in keys {
            let path = format!("{locale}/{group}/{key}");
            let template = messages
                .0
                .get(key)
                .ok_or_else(|| format!("{path} [missing]"))?;
            if template.trim().is_empty() {
                return Err(format!("{path} [blank]"));
            }
            let (arguments, literal) = parse(template).map_err(|err| format!("{path} [{err}]"))?;
            if &arguments != expected {
                return Err(format!(
                    include_str!("../i18n/build/mismatched_arguments.txt"),
                    path = path,
                    expected = expected,
                    arguments = arguments
                ));
            }
            let value = if arguments.is_empty() {
                literal
            } else {
                template.clone()
            };
            validated.insert((group, key), value);
        }
    }
    Ok(validated)
}

pub fn generate(en: &str, ja: &str) -> Result<String, String> {
    let schema = schema_for(
        ENUMS.iter().flat_map(|definition| definition.keys).copied(),
        FORMATTED,
    );
    let locales = [
        ("En", validate("en", en, &schema)?),
        ("Ja", validate("ja", ja, &schema)?),
    ];
    let mut output = String::new();
    for definition in ENUMS {
        let Enum {
            visibility,
            name,
            keys,
        } = definition;
        writeln!(
            output,
            "#[derive(Clone, Copy)]\n{visibility} enum {name} {{"
        )
        .unwrap();
        for &(_, variant) in *keys {
            writeln!(output, "    {variant},").unwrap();
        }
        writeln!(output, "}}\nimpl {name} {{").unwrap();
        writeln!(
            output,
            "    {visibility} fn in_locale(self, locale: Locale) -> &'static str {{"
        )
        .unwrap();
        writeln!(output, "        match (self, locale) {{").unwrap();
        for &key in *keys {
            let (_, variant) = key;
            for (locale, entries) in &locales {
                writeln!(
                    output,
                    "            (Self::{variant}, Locale::{locale}) => {:?},",
                    entries[&key],
                )
                .unwrap();
            }
        }
        writeln!(output, "        }}\n    }}\n}}").unwrap();
    }

    for definition in FORMATTED {
        let (_, function) = definition.key;
        write!(output, "pub(crate) fn {function}(locale: Locale").unwrap();
        for &(argument, ty) in definition.arguments {
            write!(output, ", {argument}: {ty}").unwrap();
        }
        writeln!(output, ") -> String {{\n    match locale {{").unwrap();
        for (locale, entries) in &locales {
            writeln!(
                output,
                "        Locale::{locale} => format!({:?}),",
                entries[&definition.key],
            )
            .unwrap();
        }
        writeln!(output, "    }}\n}}").unwrap();
    }
    Ok(output)
}
