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
    const N: usize = 64;
    let mut rgba = Vec::with_capacity(N * N * 4);
    for y in 0..N {
        for x in 0..N {
            let (dx, dy) = ((x as f32 - 31.5) / 31.0, (y as f32 - 31.5) / 31.0);
            let d = (dx.abs() * 0.866 + dy.abs() * 0.5).max(dy.abs());
            let bars = [0.25, 0.55, 0.8, 0.45, 0.65, 0.3];
            let i = ((dx + 0.66) / 0.22).floor();
            let bar = (0.0..6.0).contains(&i) && ((dx + 0.66) / 0.22).fract() < 0.6 && dy.abs() < bars[i as usize] * 0.75;
            let a = ((0.88 - d) * 31.0).clamp(0.0, 1.0);
            let c = if bar { [24, 26, 32] } else { [255, 176, 66] };
            rgba.extend_from_slice(&[c[0], c[1], c[2], (a * 255.0) as u8]);
        }
    }
    egui::IconData { rgba, width: N as u32, height: N as u32 }
}

#[cfg(test)]
mod tests;
