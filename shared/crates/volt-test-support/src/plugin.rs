//! Small plugins for tests, made without a compiler for WebAssembly.

use std::fmt::Write as _;
use std::io::{Cursor, Write as _};

use serde_json::{Value, json};
use zip::write::SimpleFileOptions;

/// A plugin that does the same thing each time VOLT calls it: it asks VOLT for `asks`, one
/// after the other, and answers with `answer`, or with what VOLT said to the last of them.
pub struct Script {
    pub manifest: Value,
    pub asks: Vec<(&'static str, Value)>,
    pub answer: Option<Value>,
}

impl Script {
    pub fn new(id: &str) -> Self {
        Self {
            manifest: json!({
                "plugin": 1, "id": id, "name": { "en": "Demo", "de": "Vorführung" }, "version": "1.0.0",
                "permissions": ["titles", "library", "people", "notifications", "internet", "home_network"],
                "pages": [
                    { "id": "main", "where": "player", "title": { "en": "Demo page", "de": "Vorführseite" } },
                    { "id": "manage", "where": "admin", "title": "Manage" },
                ],
            }),
            asks: Vec::new(),
            answer: Some(json!({ "ok": {} })),
        }
    }

    #[must_use]
    pub fn asks(mut self, method: &'static str, input: Value) -> Self {
        self.asks.push((method, input));
        self
    }

    #[must_use]
    pub fn answers(mut self, answer: Value) -> Self {
        self.answer = Some(answer);
        self
    }

    /// Answers with what VOLT said last.
    #[must_use]
    pub fn repeats_volt(mut self) -> Self {
        self.answer = None;
        self
    }

    /// Changes something in `plugin.json`.
    #[must_use]
    pub fn with(mut self, field: &str, value: Value) -> Self {
        self.manifest[field] = value;
        self
    }

    /// The plugin's code, as text.
    fn code(&self) -> String {
        let mut data = String::new();
        let mut end = 8;
        let mut place = |value: &Value| {
            let text = value.to_string();
            let _ = write!(data, "(data (i32.const {end}) \"");
            for byte in text.bytes() {
                let _ = write!(data, "\\{byte:02x}");
            }
            data.push_str("\")");
            let place = (end, text.len());
            end += text.len();
            place
        };
        let mut body = String::new();
        for (method, input) in &self.asks {
            let (start, length) = place(&json!({ "method": method, "input": input }));
            let _ = write!(body, "(local.set $said (call $volt (i32.const {start}) (i32.const {length})))");
        }
        match &self.answer {
            Some(answer) => {
                let (start, length) = place(answer);
                let _ = write!(body, "(i64.const {})", ((start as u64) << 32) | length as u64);
            }
            None => body.push_str("(local.get $said)"),
        }
        format!(
            r#"(module
                (import "volt" "host_call" (func $volt (param i32 i32) (result i64)))
                (memory (export "memory") 64)
                (global $next (mut i32) (i32.const 1048576))
                {data}
                (func (export "volt_alloc") (param i32) (result i32)
                    (global.get $next)
                    (global.set $next (i32.add (global.get $next) (local.get 0))))
                (func (export "volt_call") (param i32 i32) (result i64) (local $said i64) {body}))"#
        )
    }

    pub fn zip(&self) -> Vec<u8> {
        let code = wat::parse_str(self.code()).expect("the script is valid WebAssembly");
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, content) in [("plugin.json", self.manifest.to_string().into_bytes()), ("plugin.wasm", code)] {
            zip.start_file(name, SimpleFileOptions::default()).expect("a zip in memory");
            zip.write_all(&content).expect("a zip in memory");
        }
        zip.finish().expect("a zip in memory").into_inner()
    }
}
