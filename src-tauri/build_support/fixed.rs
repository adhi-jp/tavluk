use crate::language::{Formatted, Key, schema_for, validate};
use std::fmt::Write;

macro_rules! define_fixed {
    (
        $(
            $group:ident {
                $( const $constant:ident; )*
                $( fn $function:ident($($arg:ident: $ty:ty),+); )*
            }
        )+
    ) => {
        const KEYS: &[Key] = &[
            $($( (stringify!($group), stringify!($constant)), )*)+
        ];
        const FORMATTED: &[Formatted] = &[
            $(
                $(
                    Formatted {
                        key: (stringify!($group), stringify!($function)),
                        arguments: &[$( (stringify!($arg), stringify!($ty)), )+],
                    },
                )*
            )+
        ];
    };
}

include!("fixed_schema.rs");

pub fn generate(source: &str) -> Result<String, String> {
    let schema = schema_for(KEYS.iter().copied(), FORMATTED);
    let entries = validate("fixed", source, &schema)?;
    let mut output = String::new();
    for group in schema.keys() {
        writeln!(output, "pub mod {group} {{").unwrap();
        for &key in KEYS.iter().filter(|&&(feature, _)| feature == *group) {
            let (_, name) = key;
            writeln!(output, "    pub const {name}: &str = {:?};", entries[&key]).unwrap();
        }
        for definition in FORMATTED.iter().filter(|item| item.key.0 == *group) {
            let (_, function) = definition.key;
            write!(output, "    pub fn {function}(").unwrap();
            for (index, &(argument, ty)) in definition.arguments.iter().enumerate() {
                if index != 0 {
                    write!(output, ", ").unwrap();
                }
                write!(output, "{argument}: {ty}").unwrap();
            }
            writeln!(
                output,
                ") -> String {{\n        format!({:?})\n    }}",
                entries[&definition.key]
            )
            .unwrap();
        }
        writeln!(output, "}}").unwrap();
    }
    Ok(output)
}
