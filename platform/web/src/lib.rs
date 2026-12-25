//! Starts HexaMusic on the canvas of `index.html`.
#![cfg(target_arch = "wasm32")]

use wasm_bindgen::prelude::*;

#[wasm_bindgen(start)]
pub async fn main() -> Result<(), JsValue> {
    // index.html asks for this when the first attempt failed.
    let old = web_sys::window().and_then(|w| w.location().search().ok()).is_some_and(|s| s.contains("webgl"));
    let opts = eframe::WebOptions { wgpu_options: hexamusic::gpu::options(!old), ..Default::default() };
    let canvas = web_sys::window().and_then(|w| w.document()).and_then(|d| d.get_element_by_id("app")).ok_or("The page has no canvas")?;
    let start: eframe::AppCreator = Box::new(|cc| Ok(Box::new(hexamusic::app::App::start(cc))));
    eframe::WebRunner::new().start(canvas.dyn_into()?, opts, start).await
}
