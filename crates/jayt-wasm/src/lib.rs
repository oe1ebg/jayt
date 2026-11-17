//! `jayt-wasm`: the wasm-bindgen glue between `jayt-core` and the JavaScript package `jayt` (SPEC R14, ADR 0015).
//!
//! * `jayt_core::api` (with its `machine` module) is the plain-data API both language bindings share (bytes, JSON values,
//!   errors, records; contract `spec/dictionary/binding_api.json`) and carries the unit tests;
//! * this file converts it to and from JavaScript values and nothing else: documents are plain objects, files are
//!   `Uint8Array`, an error is thrown as `{kind, message, offset?, region?}` (the package turns it into `JaytError`).
//!
//! The crate-level `allow(unsafe_code)` is for the code the wasm-bindgen macros generate; nothing here is `unsafe`.
#![allow(unsafe_code)]

use js_sys::{Array, Object, Reflect, Uint8Array};
use serde::{Deserialize, Serialize};
use serde_json::Value;
#[cfg(feature = "write")]
use std::collections::BTreeMap;
use wasm_bindgen::prelude::*;

use jayt_core::api::machine::{BaudArg, Machine, ReadOptions, Record};
#[cfg(feature = "write")]
use jayt_core::api::machine::{Ft3185WriteOptions, Ftx1WriteOptions};
use jayt_core::api::{self, ApiError, ApiResult, BuildOptions, Built, ConvertOptions, Template};

// ---- conversion ------------------------------------------------------------------------------------------------------------

fn set(o: &Object, key: &str, value: impl Into<JsValue>) {
    // setting a property on a fresh plain object cannot fail
    let _ = Reflect::set(o, &JsValue::from_str(key), &value.into());
}

fn error_to_js(e: ApiError) -> JsValue {
    let o = Object::new();
    set(&o, "kind", e.kind);
    set(&o, "message", e.message);
    if let Some(offset) = e.offset {
        set(&o, "offset", offset as f64);
    }
    if let Some(region) = e.region {
        set(&o, "region", region);
    }
    o.into()
}

/// A JSON value as a JavaScript value: objects are plain objects, numbers are numbers.
fn json_to_js(v: &Value) -> ApiResult<JsValue> {
    v.serialize(&serde_wasm_bindgen::Serializer::json_compatible())
        .map_err(|e| ApiError::new("json", e.to_string()))
}

fn js_to_json(v: JsValue) -> ApiResult<Value> {
    if v.is_undefined() || v.is_null() {
        return Ok(Value::Null);
    }
    serde_wasm_bindgen::from_value(v)
        .map_err(|e| ApiError::request(format!("not a JSON value: {e}")))
}

fn js_to<T: for<'de> Deserialize<'de>>(v: JsValue, what: &str) -> ApiResult<T> {
    serde_wasm_bindgen::from_value(v).map_err(|e| ApiError::request(format!("{what}: {e}")))
}

fn out(r: ApiResult<Value>) -> Result<JsValue, JsValue> {
    r.and_then(|v| json_to_js(&v)).map_err(error_to_js)
}

fn document_arg(v: JsValue) -> ApiResult<Value> {
    match js_to_json(v)? {
        d @ Value::Object(_) => Ok(d),
        _ => Err(ApiError::request("the document must be an object")),
    }
}

fn bytes_to_js(bytes: &[u8]) -> JsValue {
    Uint8Array::from(bytes).into()
}

/// The facts of a built file as an object with the bytes as `Uint8Array` under `data`.
fn built_to_js(b: &Built) -> ApiResult<JsValue> {
    let facts = json_to_js(&b.facts)?;
    let o = Object::from(facts);
    set(&o, "data", bytes_to_js(&b.bytes));
    Ok(o.into())
}

/// A `Uint8Array` is a template file; a plain object is a radio document; `undefined` or `null` is no template.
fn template_arg(v: JsValue) -> ApiResult<Option<Template>> {
    if v.is_undefined() || v.is_null() {
        return Ok(None);
    }
    if v.is_instance_of::<Uint8Array>() {
        return Ok(Some(Template::Bytes(Uint8Array::new(&v).to_vec())));
    }
    Ok(Some(Template::Document(document_arg(v)?)))
}

fn slots_arg(v: JsValue) -> ApiResult<Option<Vec<i64>>> {
    if v.is_undefined() || v.is_null() {
        return Ok(None);
    }
    js_to(v, "slots must be a list of integers").map(Some)
}

// ---- files -------------------------------------------------------------------------------------------------------------------

#[wasm_bindgen]
pub fn detect(bytes: &[u8]) -> Result<JsValue, JsValue> {
    out(api::detect(bytes))
}

#[wasm_bindgen]
pub fn check(bytes: &[u8], strict: Option<bool>) -> Result<JsValue, JsValue> {
    out(api::check(bytes, strict.unwrap_or(false)))
}

#[wasm_bindgen]
pub fn info(bytes: &[u8]) -> Result<JsValue, JsValue> {
    out(api::info(bytes))
}

#[wasm_bindgen(js_name = exportDocument)]
pub fn export_document(
    bytes: &[u8],
    lossless: Option<bool>,
    country: Option<String>,
) -> Result<JsValue, JsValue> {
    out(api::export_document(
        bytes,
        lossless.unwrap_or(false),
        country.as_deref(),
    ))
}

#[wasm_bindgen]
pub fn build(
    document: JsValue,
    template: JsValue,
    to: Option<String>,
    country: Option<String>,
    region: Option<String>,
    force: Option<bool>,
) -> Result<JsValue, JsValue> {
    let run = || -> ApiResult<JsValue> {
        let options = BuildOptions {
            template: template_arg(template)?,
            to,
            country,
            region,
            force: force.unwrap_or(false),
        };
        built_to_js(&api::build(&document_arg(document)?, &options)?)
    };
    run().map_err(error_to_js)
}

#[wasm_bindgen]
pub fn convert(
    document: JsValue,
    to_radio: &str,
    template: JsValue,
    region: Option<String>,
    to: Option<String>,
    force: Option<bool>,
) -> Result<JsValue, JsValue> {
    let run = || -> ApiResult<JsValue> {
        let options = ConvertOptions {
            template: template_arg(template)?,
            region,
            to,
            force: force.unwrap_or(false),
        };
        let c = api::convert(&document_arg(document)?, to_radio, &options)?;
        let o = Object::new();
        set(&o, "document", json_to_js(&c.document)?);
        set(&o, "notes", json_to_js(&Value::from(c.notes))?);
        if let Some(b) = &c.built {
            set(&o, "file", built_to_js(b)?);
        }
        Ok(o.into())
    };
    run().map_err(error_to_js)
}

#[wasm_bindgen]
pub fn diff(old: &[u8], new: &[u8]) -> Result<JsValue, JsValue> {
    out(api::diff(old, new))
}

#[wasm_bindgen]
pub fn dump(bytes: &[u8], region: &str, decoded: Option<bool>) -> Result<JsValue, JsValue> {
    out(api::dump_region(bytes, region, decoded.unwrap_or(false)))
}

#[wasm_bindgen]
pub fn regions(bytes: &[u8]) -> Result<JsValue, JsValue> {
    out(api::regions(bytes))
}

// ---- documents ------------------------------------------------------------------------------------------------------------------

#[wasm_bindgen(js_name = documentToYaml)]
pub fn document_to_yaml(document: JsValue) -> Result<String, JsValue> {
    document_arg(document)
        .map(|d| api::document_to_yaml(&d))
        .map_err(error_to_js)
}

#[wasm_bindgen(js_name = documentFromYaml)]
pub fn document_from_yaml(text: &str) -> Result<JsValue, JsValue> {
    out(api::document_from_yaml(text))
}

#[wasm_bindgen(js_name = channelsGet)]
pub fn channels_get(
    document: JsValue,
    list: Option<String>,
    slots: JsValue,
) -> Result<JsValue, JsValue> {
    out((|| {
        api::channels_get(
            &document_arg(document)?,
            list.as_deref(),
            slots_arg(slots)?.as_deref(),
        )
    })())
}

#[wasm_bindgen(js_name = channelsSet)]
pub fn channels_set(
    document: JsValue,
    slot: f64,
    fields: JsValue,
    list: Option<String>,
) -> Result<JsValue, JsValue> {
    out((|| {
        let Value::Object(fields) = js_to_json(fields)? else {
            return Err(ApiError::request("fields must be an object"));
        };
        api::channels_set(
            &document_arg(document)?,
            list.as_deref(),
            integer(slot, "slot")?,
            &fields,
        )
    })())
}

#[wasm_bindgen(js_name = channelsDelete)]
pub fn channels_delete(
    document: JsValue,
    slots: JsValue,
    list: Option<String>,
) -> Result<JsValue, JsValue> {
    out((|| {
        let slots = slots_arg(slots)?
            .ok_or_else(|| ApiError::request("slots must be a list of integers"))?;
        api::channels_delete(&document_arg(document)?, list.as_deref(), &slots)
    })())
}

#[wasm_bindgen(js_name = settingsGet)]
pub fn settings_get(document: JsValue, setting: Option<String>) -> Result<JsValue, JsValue> {
    out((|| {
        api::settings_get(&document_arg(document)?, setting.as_deref())
    })())
}

#[wasm_bindgen(js_name = settingsSet)]
pub fn settings_set(document: JsValue, setting: &str, value: JsValue) -> Result<JsValue, JsValue> {
    out((|| {
        api::settings_set(&document_arg(document)?, setting, &js_to_json(value)?)
    })())
}

fn limit_arg(limit: Option<f64>) -> ApiResult<Option<i64>> {
    limit.map(|n| integer(n, "limit")).transpose()
}

fn integer(n: f64, what: &str) -> ApiResult<i64> {
    if n.is_finite() && n.fract() == 0.0 && n.abs() <= 9_007_199_254_740_991.0 {
        Ok(n as i64)
    } else {
        Err(ApiError::request(format!("{what} must be an integer")))
    }
}

// ---- lookups ----------------------------------------------------------------------------------------------------------------------

#[wasm_bindgen(js_name = specVersion)]
pub fn spec_version() -> Result<JsValue, JsValue> {
    out(api::spec_version())
}

#[wasm_bindgen(js_name = dictLookup)]
pub fn dict_lookup(key: &str, limit: Option<f64>) -> Result<JsValue, JsValue> {
    out(limit_arg(limit).and_then(|l| api::dict_lookup(key, l)))
}

#[wasm_bindgen(js_name = dictSearch)]
pub fn dict_search(query: &str, limit: Option<f64>) -> Result<JsValue, JsValue> {
    out(limit_arg(limit).and_then(|l| api::dict_search(query, l)))
}

#[wasm_bindgen(js_name = catDescribe)]
pub fn cat_describe(command: &str, radio: Option<String>) -> Result<JsValue, JsValue> {
    out(api::cat_describe(command, radio.as_deref()))
}

#[wasm_bindgen]
pub fn tones(radio: Option<String>) -> Result<JsValue, JsValue> {
    out(api::tones(radio.as_deref()))
}

#[wasm_bindgen(js_name = channelLists)]
pub fn channel_lists(radio: &str) -> Result<JsValue, JsValue> {
    out(api::channel_lists(radio))
}

#[wasm_bindgen(js_name = linkSettings)]
pub fn link_settings(radio: &str) -> Result<JsValue, JsValue> {
    out(api::link_settings(radio))
}

#[wasm_bindgen(js_name = classifyPorts)]
pub fn classify_ports(ports: JsValue) -> Result<JsValue, JsValue> {
    out((|| api::classify_ports(&js_to_json(ports)?))())
}

/// The error kinds of the contract, from the embedded spec.
#[wasm_bindgen(js_name = errorKinds)]
pub fn error_kinds() -> Result<JsValue, JsValue> {
    out(api::error_kinds().map(Value::from))
}

// ---- machines ------------------------------------------------------------------------------------------------------------------------

fn record_to_js(r: &Record) -> ApiResult<JsValue> {
    let o = Object::new();
    match r {
        Record::Send { frame, entry } => {
            set(&o, "type", "send");
            set(&o, "frame", bytes_to_js(frame));
            set(&o, "entry", entry.as_str());
        }
        Record::Wait { seconds } => {
            set(&o, "type", "wait");
            set(&o, "seconds", *seconds);
        }
        Record::SetBaud { baud } => {
            set(&o, "type", "set_baud");
            set(&o, "baud", *baud);
        }
        Record::SaveBackup {
            image,
            ex,
            cat,
            identity,
        } => {
            set(&o, "type", "save_backup");
            set(&o, "image", bytes_to_js(image));
            set(&o, "ex", json_to_js(ex)?);
            set(&o, "cat", json_to_js(cat)?);
            set(&o, "identity", json_to_js(identity)?);
        }
        Record::Progress {
            phase,
            unit,
            done,
            total,
        } => {
            set(&o, "type", "progress");
            set(&o, "phase", phase.as_str());
            set(&o, "unit", unit.as_str());
            set(&o, "done", *done as f64);
            set(&o, "total", *total as f64);
        }
        Record::Done {
            status,
            image,
            details,
        } => {
            set(&o, "type", "done");
            set(&o, "status", status.as_str());
            set(
                &o,
                "image",
                image.as_deref().map_or(JsValue::NULL, bytes_to_js),
            );
            set(&o, "details", json_to_js(details)?);
        }
        Record::Failed {
            status,
            reason,
            gate,
            message,
            details,
        } => {
            set(&o, "type", "failed");
            set(&o, "status", status.as_str());
            set(&o, "reason", reason.as_str());
            set(
                &o,
                "gate",
                gate.as_deref().map_or(JsValue::NULL, JsValue::from_str),
            );
            set(&o, "message", message.as_str());
            set(&o, "details", json_to_js(details)?);
        }
    }
    Ok(o.into())
}

fn records_to_js(records: ApiResult<Vec<Record>>) -> Result<JsValue, JsValue> {
    (|| {
        let list = Array::new();
        for r in records? {
            list.push(&record_to_js(&r)?);
        }
        Ok(list.into())
    })()
    .map_err(error_to_js)
}

fn baud_arg(v: &Value) -> ApiResult<BaudArg> {
    match v {
        Value::Null => Ok(BaudArg::Default),
        Value::String(s) if s == "default" => Ok(BaudArg::Default),
        Value::String(s) if s == "auto" => Ok(BaudArg::Auto),
        Value::Number(n) => n
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .map(BaudArg::Fixed)
            .ok_or_else(|| ApiError::request("baud must be a positive integer")),
        other => Err(ApiError::request(format!(
            "baud must be \"default\", \"auto\" or a number, not {other}"
        ))),
    }
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields, rename_all = "camelCase", default)]
struct ReadOptionsJs {
    baud: Value,
    plan: Option<String>,
    ex_keys: Option<Vec<String>>,
    opt_ins: Option<Vec<String>>,
    cat: Option<bool>,
    p105: Option<bool>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields, default)]
struct IdentifyOptionsJs {
    baud: Value,
}

fn options_js<T: for<'de> Deserialize<'de> + Default>(v: JsValue, what: &str) -> ApiResult<T> {
    if v.is_undefined() || v.is_null() {
        return Ok(T::default());
    }
    // through a JSON value, so that `deny_unknown_fields` of the option structs holds
    serde_json::from_value(js_to_json(v)?).map_err(|e| ApiError::request(format!("{what}: {e}")))
}

/// The options of `Ftx1Write` but for `target`, which is a `Uint8Array` and is taken apart first.
#[cfg(feature = "write")]
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields, rename_all = "camelCase", default)]
struct Ftx1WriteOptionsJs {
    live: bool,
    backup_dir_given: bool,
    all_blocks: bool,
    pmg: bool,
    opt_ins: Option<Vec<String>>,
    ex_target: Option<BTreeMap<String, String>>,
    cat_target: Option<Vec<String>>,
    backup_ve0: Option<String>,
    restart_wait: Option<f64>,
    restart_limit: Option<f64>,
    keys: Option<Vec<i64>>,
    key_seed: Option<u64>,
}

/// The options of `Ft3185Write` but for `target` and `backup`.
#[cfg(feature = "write")]
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields, default)]
struct Ft3185WriteOptionsJs {
    live: bool,
}

/// The options object of a write machine without its byte-array properties, and those properties. A property that is
/// not a `Uint8Array` is an error; `target` is required.
#[cfg(feature = "write")]
fn split_bytes(
    options: &JsValue,
    what: &str,
    names: &[&str],
) -> ApiResult<(JsValue, Vec<Option<Vec<u8>>>)> {
    if !options.is_object() {
        return Err(ApiError::request(format!(
            "{what} needs an options object with the bytes `target`"
        )));
    }
    let rest = Object::assign(&Object::new(), &Object::from(options.clone()));
    // (a number that is not finite would become `null` in JSON, which means "default": refuse it here)
    for entry in Object::entries(&rest).iter() {
        let pair = Array::from(&entry);
        let key = pair.get(0).as_string().unwrap_or_default();
        if pair.get(1).as_f64().is_some_and(|n| !n.is_finite()) {
            return Err(ApiError::request(format!(
                "{what}: {key} must be a finite number"
            )));
        }
    }
    let mut found = Vec::new();
    for name in names {
        let key = JsValue::from_str(name);
        let v = Reflect::get(options, &key).unwrap_or(JsValue::UNDEFINED);
        let _ = Reflect::delete_property(&rest, &key);
        if v.is_undefined() || v.is_null() {
            found.push(None);
        } else if v.is_instance_of::<Uint8Array>() {
            found.push(Some(Uint8Array::new(&v).to_vec()));
        } else {
            return Err(ApiError::request(format!(
                "{what}: {name} must be a Uint8Array"
            )));
        }
    }
    if found.first().is_some_and(Option::is_none) {
        return Err(ApiError::request(format!(
            "{what} needs the bytes `target`"
        )));
    }
    Ok((rest.into(), found))
}

/// A JavaScript class around a [`Machine`] with the event methods of ADR 0015.
macro_rules! machine_class {
    ($name:ident, $doc:literal, $make:expr) => {
        #[doc = $doc]
        #[wasm_bindgen]
        pub struct $name {
            inner: Machine,
        }

        #[wasm_bindgen]
        impl $name {
            #[wasm_bindgen(constructor)]
            pub fn new(options: JsValue) -> Result<$name, JsValue> {
                let make: fn(JsValue) -> ApiResult<Machine> = $make;
                make(options)
                    .map(|inner| $name { inner })
                    .map_err(error_to_js)
            }

            /// `ftx1` or `ft3185`.
            #[wasm_bindgen(getter)]
            pub fn radio(&self) -> String {
                self.inner.radio().to_owned()
            }

            /// The rate to open the port at.
            #[wasm_bindgen(getter, js_name = openBaud)]
            pub fn open_baud(&self) -> u32 {
                self.inner.open_baud()
            }

            /// The gate path of the machine (`read` or `write`).
            #[wasm_bindgen(getter)]
            pub fn path(&self) -> String {
                self.inner.path().to_owned()
            }

            pub fn start(&mut self) -> Result<JsValue, JsValue> {
                records_to_js(Ok(self.inner.start()))
            }

            pub fn feed(&mut self, bytes: &[u8]) -> Result<JsValue, JsValue> {
                records_to_js(Ok(self.inner.feed(bytes)))
            }

            pub fn tick(&mut self, seconds: f64) -> Result<JsValue, JsValue> {
                records_to_js(self.inner.tick(seconds))
            }

            pub fn disconnected(&mut self) -> Result<JsValue, JsValue> {
                records_to_js(Ok(self.inner.disconnected()))
            }

            #[wasm_bindgen(js_name = backupSaved)]
            pub fn backup_saved(&mut self) -> Result<JsValue, JsValue> {
                records_to_js(Ok(self.inner.backup_saved()))
            }
        }
    };
}

machine_class!(
    Ftx1Identify,
    "FTX-1 identity: the optional baud search, `ID;`, `VE0;`..`VE5;`, A2 and A1 (read path).",
    |o| {
        let o: IdentifyOptionsJs = options_js(o, "Ftx1Identify options")?;
        Machine::ftx1_identify(baud_arg(&o.baud)?)
    }
);

machine_class!(
    Ftx1Read,
    "FTX-1 read: identity, the image blocks of the plan, EX reads and the optional reads the opt-ins open (read path).",
    |o| {
        let o: ReadOptionsJs = options_js(o, "Ftx1Read options")?;
        Machine::ftx1_read(&ReadOptions {
            baud: baud_arg(&o.baud)?,
            plan: o.plan,
            ex_keys: o.ex_keys.unwrap_or_default(),
            opt_ins: o.opt_ins.unwrap_or_default(),
            cat: o.cat,
            p105: o.p105,
        })
    }
);

machine_class!(Ft3185Read, "FT-3185 clone receive (read path).", |o| {
    if !(o.is_undefined() || o.is_null()) {
        return Err(ApiError::request("Ft3185Read takes no options"));
    }
    Machine::ft3185_read()
});

#[cfg(feature = "write")]
machine_class!(
    Ftx1Write,
    "FTX-1 write (write path): a dry run unless `live`; a live write identifies the radio, hands over a full backup (`save_backup`), writes the blocks that differ, restarts the radio, reads back and compares, then sets the EX and CAT items.",
    |o| {
        let (rest, mut bytes) = split_bytes(&o, "Ftx1Write", &["target"])?;
        let rest: Ftx1WriteOptionsJs = options_js(rest, "Ftx1Write options")?;
        Machine::ftx1_write(&Ftx1WriteOptions {
            target: bytes.remove(0).unwrap_or_default(),
            live: rest.live,
            backup_dir_given: rest.backup_dir_given,
            all_blocks: rest.all_blocks,
            pmg: rest.pmg,
            opt_ins: rest.opt_ins.unwrap_or_default(),
            ex_target: rest.ex_target.unwrap_or_default(),
            cat_target: rest.cat_target.unwrap_or_default(),
            backup_ve0: rest.backup_ve0,
            restart_wait: rest.restart_wait,
            restart_limit: rest.restart_limit,
            keys: rest.keys.unwrap_or_default(),
            key_seed: rest.key_seed,
        })
    }
);

// The write exports exist only with the `write` feature (on by default). The web build uses the package built without
// it, so a write path cannot be reached from the web tool (ADR 0017); tests/unit of `jayt-js` checks the built packages.
#[cfg(feature = "write")]
machine_class!(
    Ft3185Write,
    "FT-3185 clone write (write path): a dry run unless `live`; refuses a target or backup of the wrong size or model, then answers the radio's requests with slices of the target.",
    |o| {
        let (rest, mut bytes) = split_bytes(&o, "Ft3185Write", &["target", "backup"])?;
        let rest: Ft3185WriteOptionsJs = options_js(rest, "Ft3185Write options")?;
        let backup = bytes.remove(1);
        Machine::ft3185_write(&Ft3185WriteOptions {
            target: bytes.remove(0).unwrap_or_default(),
            live: rest.live,
            backup,
        })
    }
);

#[cfg(test)]
mod tests {
    #[cfg(feature = "write")]
    #[test]
    fn write_items_exist_with_the_write_feature() {
        let name = std::any::type_name::<super::Ftx1Write>();
        assert!(name.ends_with("Ftx1Write"));
        let name = std::any::type_name::<super::Ft3185Write>();
        assert!(name.ends_with("Ft3185Write"));
        let _ = super::Ftx1WriteOptionsJs::default();
        let _ = super::Ft3185WriteOptionsJs::default();
    }

    // Without the feature the write items are not compiled: naming them would fail to build, so this state is checked
    // through the feature flag; the wasm exports of the built package are checked by tests/unit of `jayt-js`.
    #[cfg(not(feature = "write"))]
    #[test]
    fn write_items_are_absent_without_the_write_feature() {
        const { assert!(!cfg!(feature = "write")) };
    }
}
