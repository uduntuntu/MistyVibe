use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::ffi::OsString;
use std::fs;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::Path;

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Case {
    pub id: String,
    pub operation: String,
    pub mode: String,
    pub argv: Vec<Vec<u8>>,
    pub stdin: Vec<u8>,
    pub transport: String,
    pub oracle: Oracle,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Oracle {
    Inspect,
    Direct,
    DirectPolicy,
    Policy,
    Reject,
    FuzzerPrintf,
    FuzzerObservation(String),
    ClosedOutput,
    SelfSignal,
}

impl Case {
    pub fn args(&self) -> Vec<OsString> {
        let flag = match self.mode.as_str() {
            "force" => Some("-f"),
            "force-long" => Some("--force"),
            _ => None,
        };
        flag.into_iter()
            .map(OsString::from)
            .chain(self.argv.iter().cloned().map(OsString::from_vec))
            .collect()
    }

    pub fn actual_input(&self) -> Vec<u8> {
        let mut data = self.stdin.clone();
        if self.transport == "here" {
            data.push(b'\n');
        }
        data
    }

    pub fn is_default(&self) -> bool {
        self.mode == "default"
    }
}

pub fn bytes(data: &[u8]) -> Value {
    match std::str::from_utf8(data) {
        Ok(s) => json!(s),
        Err(_) => json!({"hex": data.iter().map(|b| format!("{b:02x}")).collect::<String>()}),
    }
}
pub fn unbytes(value: &Value) -> Result<Vec<u8>> {
    if let Some(s) = value.as_str() {
        return Ok(s.as_bytes().to_vec());
    }
    let hex = value
        .get("hex")
        .and_then(Value::as_str)
        .ok_or("not a byte value")?;
    if hex.len() % 2 != 0 || !hex.is_ascii() {
        return Err("invalid hex".into());
    }
    (0..hex.len())
        .step_by(2)
        .map(|i| Ok(u8::from_str_radix(&hex[i..i + 2], 16)?))
        .collect()
}
pub fn write_json(path: &Path, value: &impl Serialize) -> Result<()> {
    fs::write(path, serde_json::to_vec_pretty(value)?)?;
    Ok(())
}
pub fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}
pub fn args(values: &[&str]) -> Vec<Vec<u8>> {
    values.iter().map(|v| v.as_bytes().to_vec()).collect()
}
pub fn os_bytes(v: &OsString) -> Vec<u8> {
    v.as_os_str().as_bytes().to_vec()
}

pub fn pair(
    id: &str,
    operation: &str,
    argv: Vec<Vec<u8>>,
    data: Vec<u8>,
    transport: &str,
    oracle: Oracle,
) -> Vec<Case> {
    ["default", "force"]
        .into_iter()
        .map(|mode| Case {
            id: format!("{id}-{mode}"),
            operation: operation.into(),
            mode: mode.into(),
            argv: argv.clone(),
            stdin: data.clone(),
            transport: transport.into(),
            oracle: oracle.clone(),
        })
        .collect()
}
