# HexaMusic

HexaMusic is a multitrack music editor for Windows, Linux, macOS, Android and the web, written in Rust with egui/eframe.
It is one of the Hexa apps, which look and work alike. `README.md` says what it can do.

## Code
- `model.rs`, `params.rs`: the document, and the table that describes every knob.
- `engine.rs`, `dsp.rs`, `fx.rs`: playback, instruments, effects; the same for playing and for export.
- `audio.rs`, `io.rs`, `edit.rs`, `job.rs`: devices, files, editing, slow work. `app.rs`, `ui/`: state and interface.
- `src/platform/`: what differs between systems. `platform/`: website, Android, packaging.

## Checks
- Run `cargo test` before every commit and, after touching `#[cfg]` lines or web code, build the website.
- No sound card is needed. `cargo test --lib real_ -- --ignored --nocapture` uses real devices, silently.
- Website: `build-web.ps1`. Android: `build-android.ps1`.

## Rules
- Nothing in the audio path may allocate or wait while playing.
- The version is also in `platform/android/AndroidManifest.xml` (raise `versionCode` too) and the `Cargo.toml` files in
  `platform/android`, `platform/engine` and `platform/web`.
- Its files end in `.hexamusic`. Older `.hexa` files must keep opening.
- The look comes from `vendor/hexa-ui`, a copy of the shared `Software\Shared\hexa-ui`. Never edit the copy: change the
  shared one and run `Software\Shared\sync.ps1`. Without that folder, leave the shared look as it is and say so.
- For colours use `hexa_ui::Palette` or this app's own theme constants. Dark is the default and greys stay neutral.
- Releases and the website are made only with `Software\release.ps1`. Raise the version in `Cargo.toml` first.
- Commit every finished change once its tests pass. Push and publish only when asked.
- The `target` folder holds only build output.
- The code is public, under 0BSD (`LICENSE`): commit no private data, addresses or keys. After changing a library or font, run
  `python -X utf8 Shared/licence/make.py <App>` in the `Software` folder, which renews `THIRD-PARTY.txt`.
- On the web, eframe draws with `glow` (see `Cargo.toml`), not wgpu, whose WebGL drawing stays empty in Safari on the iPhone simulator.
