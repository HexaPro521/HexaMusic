# HexaMusic

A multitrack music editor for Windows, macOS, Linux, Android and the web, written in Rust.
All versions share the same engine, project format and interface, so a project made on one opens on the others.
Press F1 (or Help) inside the program for shortcuts. **File > Open demo song** shows most features at once.

## Windows

    cargo run --release            # start it
    cargo test                     # no sound card needed

The finished program is `target\release\hexamusic.exe`; it needs no other files.

## Linux

    sh platform/linux/package.sh   # writes a .deb and a .tar.gz to dist

Install the package with `sudo apt install ./HexaMusic-*.deb`, or unpack the archive and run `hexamusic`.
The released files need a 64-bit PC with glibc 2.35 or newer (Ubuntu 22.04, Debian 12, Fedora 36).

## macOS

    sh platform/macos/package.sh   # on a Mac; writes a .dmg to dist

One program for Apple and Intel processors, macOS 11 or newer. Drag it to Applications.
It is not notarized by Apple, so the first start is blocked: open **System Settings > Privacy & Security**
and choose **Open Anyway**. Shortcuts use Cmd where other systems use Ctrl.

Without a Mac: GitHub builds both on its own machines, see `.github/workflows/desktop.yml`.

## Website

    .\build-web.ps1                # writes dist\web; the script lists what it needs
    node platform\web\serve.mjs    # try it at http://localhost:8080

To put it online, upload the contents of `dist\web` to any static web host. It needs no server program
and no special headers, but it must be served over **https**: browsers refuse sound and microphone otherwise.
Nothing is sent anywhere: songs stay in the visitor's browser. After the first visit it also opens offline.

## Android

    .\build-android.ps1 -Install   # writes dist\HexaMusic.apk and installs it on a connected phone

Or copy the APK to a phone and open it. Android 8 or newer; 32- and 64-bit, ARM and Intel.
It is signed with this computer's debug key. Google Play wants your own key and an app bundle (AAB), which the script does not make.

## 32-bit devices

- **Windows**: `cargo build --release --target i686-pc-windows-msvc` (once: `rustup target add i686-pc-windows-msvc`).
  Needs Windows 10 and a processor with SSE2.
- **Linux**: `TARGET=i686-unknown-linux-gnu` (PC) or `TARGET=armv7-unknown-linux-gnueabihf` (such as a Raspberry Pi 2 or newer
  with a 32-bit system) before `sh platform/linux/package.sh`; the script says what else that needs.
- **Android**: one APK holds all of them.
- **Website**: runs in 32-bit browsers as it is.
- **macOS**: 11 and newer exist only in 64-bit.

A 32-bit program can use 2 to 4 GB of memory however much the device has, so very long audio projects need a 64-bit one.

## Graphics

The interface is drawn with Vulkan or DirectX 12 on Windows, Metal on macOS, Vulkan on Linux and Android, and WebGPU in
browsers that have it. Where that is missing, OpenGL (WebGL in browsers) takes over. **Options > Devices** shows what is in use.
To choose by hand on a computer, set `WGPU_BACKEND` to `vulkan`, `dx12`, `metal` or `gl` before starting; on the website, add `?webgl`
to the address. If Vulkan crashes while the Android app starts, the app uses OpenGL from the next start until it is updated.
The sound engine runs on the processor and does not depend on any of this.

## Animations

Moved, new and deleted clips and notes, page changes, playing notes and the playhead are animated (`ui/anim.rs`).
Only the drawing moves: edits take effect at once. **Options > Animations** turns it off.

## What it does

- **Song view**: audio and MIDI clips on any number of tracks; move, copy, trim, split, join, fade, loop.
- **Piano roll**: draw, resize, velocity, quantize, swing, humanize, legato, chords, rows of chords that sound good together, arpeggios, transpose, scale highlighting, drum names.
- **Audio editor**: normalize, reverse, fades, cut, crop, gain, time stretch, pitch shift.
- **Instruments**: subtractive synth with presets, drum machine, sampler, SoundFont (.sf2) player.
- **Effects**: EQ, filter, compressor, gate, distortion, bitcrusher, chorus, phaser, tremolo, delay, reverb, width, limiter.
- **Mixer**: buses, sends, solo, mute, meters. Volume, pan and every instrument or effect knob can be automated.
- **Recording**: audio input, MIDI keyboards, or the computer keyboard; count-in and latency compensation.
- **Files**: imports WAV, MP3, FLAC, OGG, M4A, AIFF and MIDI; exports WAV, MP3, stems and MIDI.
- Undo, autosave and recovery after a crash.

## Limits

- One tempo and time signature per song.
- No VST or other plug-ins.
- Audio is stored in the project, SoundFonts are not. On Windows, macOS and Linux they are referenced by path; on Android and the web
  they are kept in the program, so load the font again after moving a project to another device.
- On Android and the web, projects live in the program's own list. Clearing the app's or browser's data deletes them;
  use **File > Save a copy as a file** for anything that matters.
- On Android, playback stops when the app is in the background.
- MIDI keyboards on the web need a browser with Web MIDI, such as Chrome or Edge.

## Code

| File | Contents |
| --- | --- |
| `model.rs`, `params.rs` | The document, and the table describing every knob |
| `engine.rs`, `dsp.rs`, `fx.rs` | Playback, instruments, effects; used live and for export |
| `audio.rs`, `io.rs`, `edit.rs` | Devices, files, audio and note editing |
| `app.rs`, `ui/` | Application state and interface |
| `job.rs` | Slow work done in the background: import, processing, export |
| `src/platform/` | What differs between desktop systems, Android and the web |
| `platform/web`, `platform/engine` | The website, and the engine alone for its audio thread and workers |
| `platform/linux`, `platform/macos` | Packaging |
| `platform/android` | The Android app's start-up code, Java part and resources |

Two more tests use real devices (silently): `cargo test --lib real_ -- --ignored --nocapture`.

MP3 export uses LAME, which is under the LGPL.

## Releases

`release.ps1` in the folder above this one makes the downloads of every Hexa app in the same way:

    ..\release.ps1 HexaMusic

They go to `Releases\HexaMusic\<version>` there, as `HexaMusic-<version>-<system>`, with their checksums.
The look (colours, fonts, the gradient, icons) is shared too: change it in `Shared\hexa-ui`, then run
`Shared\sync.ps1`, which updates the copy in `vendor/hexa-ui`.

## Licence

HexaMusic is free and open source under the [BSD Zero Clause License](LICENSE): use it, change it, share it or sell it, for any
purpose. Naming the author is welcome, but not needed. Libraries and fonts by other people keep their own licences, which are
in [THIRD-PARTY.txt](THIRD-PARTY.txt); pass that file on with the app.
