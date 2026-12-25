pub mod anim;
pub mod arrange;
mod devices;
mod dialogs;
mod mixer;
pub mod piano;
mod touch;
pub mod wave;
pub mod widgets;

/// Window icon: a hexagon holding a waveform.
pub fn icon() -> egui::IconData {
    hexa_ui::window_icon(&hexa_ui::MUSIC)
}

#[cfg(test)]
mod tests;
