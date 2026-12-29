//! Calls to the backend's commands and its progress messages.

use applib_types::{LibraryView, Settings, Step};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = ["window", "__TAURI__", "core"], js_name = invoke, catch)]
    async fn tauri_invoke(cmd: &str, args: JsValue) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(js_namespace = ["window", "__TAURI__", "event"], js_name = listen, catch)]
    async fn tauri_listen(event: &str, f: &Closure<dyn FnMut(JsValue)>)
    -> Result<JsValue, JsValue>;
}

/// The window's whole state, as the backend reads it from the disk.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct State {
    pub settings: Settings,
    pub library: Option<LibraryView>,
    pub problem: Option<String>,
}

pub async fn call<T: DeserializeOwned>(cmd: &str, args: impl Serialize) -> Result<T, String> {
    // Missing values as null and maps as objects, as the backend reads them.
    let args = args
        .serialize(&serde_wasm_bindgen::Serializer::json_compatible())
        .map_err(|e| e.to_string())?;
    match tauri_invoke(cmd, args).await {
        Ok(v) => serde_wasm_bindgen::from_value(v).map_err(|e| e.to_string()),
        Err(e) => Err(e.as_string().unwrap_or_else(|| format!("{e:?}"))),
    }
}

/// Calls `f` with the job and text of every progress message, for as long as the window
/// lives.
pub async fn on_progress(mut f: impl FnMut(String, Step) + 'static) {
    #[derive(Deserialize)]
    struct Event {
        payload: Progress,
    }
    #[derive(Deserialize)]
    struct Progress {
        job: String,
        #[serde(flatten)]
        step: Step,
    }
    let c = Closure::<dyn FnMut(JsValue)>::new(move |v| {
        if let Ok(e) = serde_wasm_bindgen::from_value::<Event>(v) {
            f(e.payload.job, e.payload.step);
        }
    });
    let _ = tauri_listen("progress", &c).await;
    c.forget();
}
