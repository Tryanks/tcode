use serde_json::{Map, Value};
use std::{env, fs, path::PathBuf};

fn main() {
    let mut translations = Map::new();
    for language in ["en", "zh-CN", "ja"] {
        let path = format!("../../locales/{language}.yml");
        println!("cargo:rerun-if-changed={path}");
        let file = fs::read_to_string(path).unwrap();
        let mut block = file.lines().skip_while(|line| *line != "web_auth:");
        block.next().expect("web_auth section");
        let fields = block
            .take_while(|line| line.starts_with("  "))
            .map(|line| {
                let (key, value) = line.trim().split_once(": ").expect("web_auth field");
                (
                    key.to_owned(),
                    serde_json::from_str(value).expect("web_auth text"),
                )
            })
            .collect();
        translations.insert(language.to_owned(), Value::Object(fields));
    }
    println!("cargo:rerun-if-changed=static/auth.mjs");
    let source = fs::read_to_string("static/auth.mjs").unwrap();
    let module = source.replace("__AUTH_LOCALES__", &Value::Object(translations).to_string());
    fs::write(
        PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("auth.mjs"),
        module,
    )
    .unwrap();
}
