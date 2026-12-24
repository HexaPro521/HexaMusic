//! Starts HexaMusic on the canvas of `index.html`.
#![cfg(target_arch = "wasm32")]

use wasm_bindgen::prelude::*;

#[wasm_bindgen(start)]
pub async fn main() -> Result<(), JsValue> {
    let canvas = web_sys::window().and_then(|w| w.document()).and_then(|d| d.get_element_by_id("app")).ok_or("The page has no canvas")?;
    let start: eframe::AppCreator = Box::new(|cc| Ok(Box::new(hexamusic::app::App::start(&cc.egui_ctx))));
    eframe::WebRunner::new().start(canvas.dyn_into()?, eframe::WebOptions::default(), start).await
}
