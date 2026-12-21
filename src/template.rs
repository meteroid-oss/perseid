use std::borrow::Cow;

use camino::Utf8Path;
use heck::{
    ToKebabCase, ToLowerCamelCase as _, ToShoutySnakeCase as _, ToSnakeCase as _,
    ToUpperCamelCase as _,
};
use itertools::Itertools as _;
use minijinja::{State, Value, path_loader, value::Kwargs};
use serde::Deserialize;

pub(crate) mod go;
pub(crate) mod ident;
pub(crate) mod rust;

pub fn env_with_dir(
    tpl_dir: &Utf8Path,
) -> Result<minijinja::Environment<'static>, minijinja::Error> {
    let mut env = minijinja::Environment::new();
    env.set_loader(path_loader(tpl_dir));
    // A pack reaches the templates of the SDK it wraps under `sdk/`, where they import each other.
    env.set_path_join_callback(|name, parent| {
        let prefix = crate::pack::SDK_TEMPLATES;
        match parent.starts_with(prefix) && !name.starts_with(prefix) {
            true => format!("{prefix}{name}").into(),
            false => name.into(),
        }
    });
    populate_env(env)
}

pub fn populate_env(
    mut env: minijinja::Environment<'static>,
) -> Result<minijinja::Environment<'static>, minijinja::Error> {
    // === Custom functions ===
    env.add_function("vec", crate::value_vec::new_value_vec);

    // === Custom filters ===

    // --- Case conversion ---
    env.add_filter("to_upper_snake_case", |s: Cow<'_, str>| {
        s.to_shouty_snake_case()
    });
    env.add_filter("to_snake_case", |s: Cow<'_, str>| s.to_snake_case());
    env.add_filter("to_rust_ident", |s: Cow<'_, str>| {
        ident::ident(&s, "snake", Some("rust"))
    });
    env.add_filter(
        "ident",
        |name: Cow<'_, str>, case: Cow<'_, str>, language: Option<Cow<'_, str>>| {
            ident::ident(&name, &case, language.as_deref())
        },
    );
    env.add_filter(
        "idents",
        |names: Vec<String>,
         case: Cow<'_, str>,
         language: Option<Cow<'_, str>>,
         owner: Cow<'_, str>| { ident::idents(&names, &case, language.as_deref(), &owner) },
    );
    env.add_filter("java_method", |name: Cow<'_, str>, id: Cow<'_, str>| {
        ident::java_method(&name, &id)
    });
    env.add_filter("enum_names", |values: Vec<String>| {
        ident::enum_names(&values)
    });
    env.add_filter("go_tag", |s: Cow<'_, str>| ident::go_tag(&s));
    env.add_test("go_taggable", |s: Cow<'_, str>| ident::go_tag(&s).is_ok());
    env.add_test("python_attr", |s: Cow<'_, str>| ident::python_attr(&s));
    env.add_filter("go_name", |s: Cow<'_, str>| go::initialisms(&s));
    // The file a Go model or resource is generated into, without its `.go`.
    env.add_filter("go_file", |s: Cow<'_, str>| {
        crate::generator::go_file_stem(s.to_snake_case())
    });
    // `tojson` leaves U+0085, U+2028 and U+2029 raw, and C# ends a string literal at each of them.
    env.add_filter(
        "tojson",
        |value: &Value, indent: Option<Value>, kwargs: Kwargs| -> Result<Value, minijinja::Error> {
            let json = minijinja::filters::tojson(value, indent, kwargs)?;
            let json = json.as_str().unwrap_or_default();
            Ok(Value::from_safe_string(escape_line_separators(json)))
        },
    );
    // `tojson` writes `'` as `\u0027`, which Rust string literals reject.
    env.add_filter("rust_str", |s: Cow<'_, str>| format!("{s:?}"));
    env.add_filter("to_rust_variant", |s: Cow<'_, str>| {
        ident::ident(&s, "pascal", Some("rust"))
    });
    env.add_filter("to_lower_camel_case", |s: Cow<'_, str>| {
        s.to_lower_camel_case()
    });
    env.add_filter("to_upper_camel_case", |s: Cow<'_, str>| {
        s.to_upper_camel_case()
    });
    env.add_filter("to_kebab_case", |s: Cow<'_, str>| s.to_kebab_case());

    // --- OpenAPI utils ---
    env.add_filter(
        "has_query_or_header_params",
        |operation: Value| -> Result<bool, minijinja::Error> {
            let query_params = operation.get_attr("query_params")?;
            let header_params = operation.get_attr("header_params")?;
            Ok(query_params.len() > Some(0) || header_params.len() > Some(0))
        },
    );
    env.add_filter(
        "has_required_query_or_header_params",
        |operation: Value| -> Result<bool, minijinja::Error> {
            let query_params = operation.get_attr("query_params")?;
            let header_params = operation.get_attr("header_params")?;
            Ok(contains_required_param(query_params)? || contains_required_param(header_params)?)
        },
    );
    env.add_filter(
        "has_non_ref_struct_enum_variants",
        |variants: Vec<Value>| -> Result<bool, minijinja::Error> {
            for v in &variants {
                let ty = v.get_attr("type")?;
                if ty.as_str().unwrap_or_default() != "ref" {
                    return Ok(true);
                }
            }
            Ok(false)
        },
    );

    // --- Comment generation ---
    // Descriptions of the model are converted already; this is for other text, such as context.
    env.add_filter("doc", |s: Cow<'_, str>| {
        crate::api::html::to_markdown(&s).into_owned()
    });
    env.add_filter(
        "to_doc_comment",
        |s: Cow<'_, str>, kwargs: Kwargs| -> Result<String, minijinja::Error> {
            let style: Cow<'_, str> = kwargs.get("style")?;
            kwargs.assert_all_used()?;
            let s = normalize_doc_text(&s);
            let s: Cow<'_, str> = match &*style {
                "go" => go::doc_text(&s).into(),
                "rust" => text_fences(&s).into(),
                _ => s.into(),
            };

            let prefix = match &*style {
                "php_field" => {
                    if !s.contains("\n") {
                        return Ok(s.into());
                    } else {
                        return Ok(s.replace("\n", "\n    * "));
                    }
                }
                "python" => {
                    return Ok(format!(r#""""{}""""#, s.replace(r#"""""#, r#"\"\"\""#)));
                }
                "java" | "kotlin" | "javascript" | "js" | "ts" | "typescript" | "php_class" => {
                    // A `*/` in the text, as in a `release/*/*` glob, would end the comment.
                    let s = if &*style == "java" {
                        java_comment(&s)
                    } else {
                        s.replace("*/", "*\\/")
                    };
                    if !s.contains("\n") {
                        return Ok(format!("/** {s} */"));
                    }
                    let lines = s
                        .lines()
                        .format_with("\n", |line, f| f(&format_args!("* {line}")));
                    return Ok(format!("/**\n{lines}\n*/"));
                }
                "rust" | "csharp" | "fsharp" => "///",
                "go" => "//",
                "ruby" => "#",
                _ => {
                    return Err(minijinja::Error::new(
                        minijinja::ErrorKind::UndefinedError,
                        "unsupported doc comment style",
                    ));
                }
            };

            Ok(s.lines()
                .format_with("\n", |line, f| {
                    // if the line is empty, we don't want to spit out a `/// `, we want to spit out a `///`
                    let space = if line.is_empty() { "" } else { " " };
                    f(&format_args!("{prefix}{space}{line}"))
                })
                .to_string())
        },
    );
    // Text safe inside any Java comment, for template spots that do not go through `to_doc_comment`.
    env.add_filter("java_comment", |s: Cow<'_, str>| java_comment(&s));
    env.add_filter(
        "with_javadoc_deprecation",
        |s: Cow<'_, str>, deprecated: bool| {
            if deprecated {
                if s.is_empty() {
                    "@deprecated".to_owned()
                } else {
                    s.into_owned() + "\n\n@deprecated"
                }
            } else {
                s.into_owned()
            }
        },
    );

    // --- Miscellaneous ---
    // Whether `text` uses `name` as a whole identifier, so templates import only what they use.
    env.add_filter(
        "mentions_ident",
        |text: Cow<'_, str>, name: Cow<'_, str>| mentions_ident(&text, &name),
    );
    env.add_filter(
        "replace_ident",
        |text: Cow<'_, str>, name: Cow<'_, str>, with: Cow<'_, str>| {
            replace_ident(&text, &name, &with)
        },
    );
    env.add_filter("strip_trailing_comma", |s: Cow<'_, str>| {
        match s.trim_end().strip_suffix(",") {
            Some(stripped) => stripped.to_string(),
            None => s.into_owned(),
        }
    });
    env.add_filter(
        "strip_trailing_str",
        |s: Cow<'_, str>, trailing_str: Cow<'_, str>| match s
            .trim_end()
            .strip_suffix(&trailing_str.to_string())
        {
            Some(stripped) => stripped.to_string(),
            None => s.into_owned(),
        },
    );
    env.add_filter(
        "generate_kt_path_str",
        |s: Cow<'_, str>, path_params: &Vec<Value>| -> Result<String, minijinja::Error> {
            let mut path_str = s.to_string();
            for field in path_params {
                let field = field.as_str().expect("Expected this to be a string");
                path_str = path_str.replace(
                    &format!("{{{field}}}"),
                    &format!("${}", field.to_lower_camel_case()),
                );
            }
            Ok(path_str)
        },
    );
    env.add_filter(
        "generate_java_path_str",
        |s: Cow<'_, str>, path_params: &Vec<Value>| -> Result<String, minijinja::Error> {
            let mut path_str = s.to_string();
            for field in path_params {
                let field = field.as_str().expect("Expected this to be a string");
                path_str = path_str.replace(&format!("{{{field}}}"), "%s");
            }
            Ok(path_str)
        },
    );
    env.add_filter(
        "generate_ruby_path_str",
        |s: Cow<'_, str>, path_params: &Vec<Value>| -> Result<String, minijinja::Error> {
            let mut path_str = s.to_string();
            for field in path_params {
                let field = field.as_str().expect("Expected this to be a string");
                path_str = path_str.replace(
                    &format!("{{{field}}}"),
                    &format!("#{{{}}}", field.to_snake_case()),
                );
            }
            Ok(path_str)
        },
    );
    env.add_filter(
        "generate_php_path_str",
        |s: Cow<'_, str>, path_params: &Vec<Value>| -> Result<String, minijinja::Error> {
            let mut path_str = s.to_string();
            for field in path_params {
                let field = field.as_str().expect("Expected this to be a string");
                path_str = path_str.replace(
                    &format!("{{{field}}}"),
                    &format!("{{${}}}", field.to_lower_camel_case()),
                );
            }
            Ok(path_str)
        },
    );

    env.add_function(
        // allows overriding the summary filename
        "set_summary_filename",
        |state: &State, filename: Cow<'_, str>| {
            state.set_temp("summary_filename", filename.into());
        },
    );

    env.add_function(
        // For java lib we need to create extra files.
        "generate_extra_file",
        |state: &State,
         filename: Cow<'_, str>,
         file_contents: Cow<'_, str>|
         -> Result<(), minijinja::Error> {
            let result = (|| -> anyhow::Result<std::path::PathBuf> {
                let output = state
                    .lookup("output_dir")
                    .ok_or_else(|| anyhow::anyhow!("Missing output directory"))?;
                let root = std::path::Path::new(
                    output
                        .as_str()
                        .ok_or_else(|| anyhow::anyhow!("Invalid output directory"))?,
                );
                let relative = std::path::Path::new(&*filename).strip_prefix(root)?;
                let actual = state
                    .lookup("_perseid_actual_output_dir")
                    .unwrap_or_else(|| output.clone());
                let actual = std::path::Path::new(
                    actual
                        .as_str()
                        .ok_or_else(|| anyhow::anyhow!("Invalid output directory"))?,
                );
                let destination = crate::fsx::relative(actual, relative)?;
                crate::fsx::write(&destination, file_contents.as_bytes())?;
                Ok(destination)
            })();
            let destination = result.map_err(|error| {
                minijinja::Error::new(minijinja::ErrorKind::InvalidOperation, error.to_string())
            })?;
            let mut files: String = state
                .get_temp("extra_generated_file")
                .and_then(|files| files.as_str().map(|files| format!("{files}\n")))
                .unwrap_or_default();
            files.push_str(&destination.to_string_lossy());
            state.set_temp("extra_generated_file", files.into());
            Ok(())
        },
    );

    env.add_filter(
        "struct_enum_ref_variants",
        |variants: Vec<Value>| -> Result<Vec<Value>, minijinja::Error> {
            variants
                .into_iter()
                .filter_map(|v| match v.get_attr("type") {
                    Ok(t) if t.as_str().unwrap_or_default() == "ref" => Some(Ok(v)),
                    Ok(_) => None,
                    Err(e) => Some(Err(e)),
                })
                .collect()
        },
    );

    env.add_filter(
        "struct_enum_struct_variants",
        |variants: Vec<Value>| -> Result<Vec<Value>, minijinja::Error> {
            variants
                .into_iter()
                .filter_map(|v| match v.get_attr("type") {
                    Ok(t) if t.as_str().unwrap_or_default() == "struct" => Some(Ok(v)),
                    Ok(_) => None,
                    Err(e) => Some(Err(e)),
                })
                .collect()
        },
    );

    env.add_filter(
        "format_json_string",
        |s: Cow<'_, str>| -> Result<String, minijinja::Error> {
            let decoded: serde_json::Value = serde_json::from_str(&s).unwrap();
            Ok(serde_json::to_string_pretty(&decoded).unwrap())
        },
    );

    env.add_function(
        "panic",
        |message: Cow<'_, str>| -> Result<String, minijinja::Error> {
            Err(minijinja::Error::new(
                minijinja::ErrorKind::InvalidOperation,
                message.to_string(),
            ))
        },
    );

    env.add_filter(
        // TODO: fix this ugly ass code :(
        // TLDR: If I have a number serde_json::Value, it does not get passed the the template correctly
        // see this issue: https://github.com/mitsuhiko/minijinja/issues/641
        "fix_serde_number_repr",
        |num: Cow<'_, str>| -> Result<i64, minijinja::Error> {
            if num.is_empty() {
                // default int example value
                return Ok(1);
            }
            if let Ok(parsed_num) = num.parse::<i64>() {
                Ok(parsed_num)
            } else {
                #[derive(Deserialize)]
                struct SerdeNum {
                    #[serde(rename = "$serde_json::private::Number")]
                    key: String,
                }
                let num: SerdeNum = serde_json::from_str(&num).unwrap();
                let parsed_num: i64 = num.key.parse().unwrap();

                Ok(parsed_num)
            }
        },
    );

    Ok(env)
}

/// `s` with the Unicode line terminators written as `\uXXXX` escapes, as in a JSON string.
fn escape_line_separators(s: &str) -> String {
    s.replace('\u{85}', "\\u0085")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}

/// Doc text with every Unicode line terminator as `\n`, so no one comment style lets text after it
/// out of the comment, and with no trailing whitespace on a line, as in a Markdown hard break.
fn normalize_doc_text(s: &str) -> String {
    s.replace(['\u{85}', '\u{2028}', '\u{2029}'], "\n")
        .split('\n')
        .map(str::trim_end)
        .join("\n")
}

/// `s` as the text of a Java comment. `javac` decodes `\uXXXX` before it reads comments, so a
/// backslash can close the comment or be an illegal escape, and a `*/` closes it.
fn java_comment(s: &str) -> String {
    s.replace('\\', "&#92;").replace("*/", "*&#47;")
}

fn mentions_ident(text: &str, name: &str) -> bool {
    let is_ident = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    !name.is_empty()
        && text.match_indices(name).any(|(start, _)| {
            !text[..start].chars().next_back().is_some_and(is_ident)
                && !text[start + name.len()..]
                    .chars()
                    .next()
                    .is_some_and(is_ident)
        })
}

/// `text` with each identifier `name` replaced, but not attributes such as `x.name`.
fn replace_ident(text: &str, name: &str, with: &str) -> String {
    let is_ident = |c: char| c.is_alphanumeric() || c == '_' || c == '.';
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find(name) {
        let end = start + name.len();
        let whole = !out
            .chars()
            .chain(rest[..start].chars())
            .next_back()
            .is_some_and(is_ident)
            && !rest[end..].chars().next().is_some_and(is_ident);
        out.push_str(&rest[..start]);
        out.push_str(if whole { with } else { name });
        rest = &rest[end..];
    }
    out + rest
}

fn contains_required_param(value: Value) -> Result<bool, minijinja::Error> {
    for p in value.try_iter()? {
        if p.get_attr("required")?.is_true() {
            return Ok(true);
        }
    }

    Ok(false)
}

/// `text` with its code fences that name no language marked as `text`: rustdoc would compile
/// them as Rust doctests, such as a spec's JSON or SSE examples.
fn text_fences(text: &str) -> String {
    let mut open = false;
    text.lines()
        .map(|line| {
            let fence = line.trim_start();
            if !(fence.starts_with("```") || fence.starts_with("~~~")) {
                return line.to_owned();
            }
            open = !open;
            match open && fence[3..].trim().is_empty() {
                true => format!("{line}text"),
                false => line.to_owned(),
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::{java_comment, mentions_ident, normalize_doc_text, replace_ident};

    #[test]
    fn replace_ident_skips_longer_names_and_attributes() {
        assert_eq!(
            replace_ident(
                "dict[str, date] | datetime | x.date | date",
                "date",
                "_dt.date"
            ),
            "dict[str, _dt.date] | datetime | x.date | _dt.date"
        );
    }

    fn doc(text: &str, style: &str) -> String {
        let mut env = minijinja::Environment::new();
        env = super::populate_env(env).unwrap();
        env.render_str(
            "{{ text | to_doc_comment(style=style) }}",
            minijinja::context! { text => text, style => style },
        )
        .unwrap()
    }

    #[test]
    fn java_comments_hide_backslashes_and_comment_ends() {
        assert_eq!(
            java_comment(r"C:\users \u002a/ */*"),
            "C:&#92;users &#92;u002a/ *&#47;*"
        );
        let out = doc(r"C:\users and \u002a/ and */*", "java");
        assert!(!out.contains('\\'));
        assert_eq!(out.matches("*/").count(), 1);
    }

    #[test]
    fn rust_doc_fences_without_a_language_are_text() {
        let out = doc("eg\n```\n[{ x: 1 }]\n```\n```json\n{}\n```", "rust");
        assert_eq!(
            out,
            "/// eg\n/// ```text\n/// [{ x: 1 }]\n/// ```\n/// ```json\n/// {}\n/// ```"
        );
    }

    #[test]
    fn unicode_line_terminators_end_doc_lines() {
        let out = doc("one\u{2028}two\u{85}three\u{2029}four", "csharp");
        assert_eq!(out, "/// one\n/// two\n/// three\n/// four");
    }

    #[test]
    fn tojson_escapes_unicode_line_terminators() {
        let env = super::populate_env(minijinja::Environment::new()).unwrap();
        let out = env
            .render_str(
                "{{ v | tojson }}",
                minijinja::context! { v => "a\u{2028}b\u{85}c\u{2029}" },
            )
            .unwrap();
        assert_eq!(out, r#""a\u2028b\u0085c\u2029""#);
    }

    #[test]
    fn doc_lines_lose_trailing_whitespace() {
        assert_eq!(
            normalize_doc_text("Line one  \nline two \n"),
            "Line one\nline two\n"
        );
        assert_eq!(
            doc("Line one  \nline two", "python"),
            "\"\"\"Line one\nline two\"\"\""
        );
    }

    #[test]
    fn mentions_ident_matches_whole_identifiers_only() {
        let text = "x: ErrorResponse2 | Foo[]; FooSerializer.parse(y)";
        assert!(mentions_ident(text, "ErrorResponse2"));
        assert!(!mentions_ident(text, "ErrorResponse"));
        assert!(mentions_ident(text, "Foo"));
        assert!(mentions_ident(text, "FooSerializer"));
        assert!(!mentions_ident(text, "Serializer"));
        assert!(!mentions_ident("$Foo", "Foo"));
        assert!(!mentions_ident(text, ""));
    }
}
