# The window toolkit for StegoCode

A working record of how the toolkit for StegoCode's window was chosen, written on 2026-12-08. It
moves to the StegoCode repository once that repository holds code. The program's plan is in the
[roadmap](../ROADMAP.md#the-program-stegocode).

## The decision

StegoCode's window is written in Rust with [Slint](https://slint.dev) 1.19, drawn by Slint's
software renderer inside a protected process:

- the process makes itself non-dumpable and forks before any window, so that no descriptor on the
  window's memory can have been opened earlier;
- it runs in a group of processes allowed no swap;
- it isolates itself once its window is up, and opens its secret fields only when every
  protection, the no-swap group and the stego core's worker are confirmed;
- passwords and secret text go into fields of the program's own, whose text lives in protected
  memory;
- files are chosen and opened by a separate process of the program's, which hands the window
  descriptors, never their content.

Slint is the one candidate that was seen working inside such a process, it is written in Rust on
the desktop, and it draws the look of the approved mockup. The reasons, the costs and the open
checks are below.

## What the window has to do

- Take passwords and secret text without leaving them where other programs, swap or a crash dump
  can reach them.
- Show many photos at once: a table with thumbnails, a large preview, tiles.
- Look the way the approved mockup does: a dark theme of its own, not a stock one.
- Offer a simple and an advanced mode, the advanced one with a passport of every setting in force.
- Run on Linux, Windows and macOS first; Android and iOS later.

## What the prototypes measured

The prototypes were throwaway programs, not kept in this repository. They ran on one laptop:
Ubuntu with Linux 7.0, GNOME on Wayland, an Intel Core i7-1260P, the root file system on LUKS, and
Yama's `ptrace_scope` at 1, which lets a process read the memory of its descendants only. Keys were
handed to each toolkit's event queue one character at a time, as a window system hands them over;
the real keyboard path through Wayland was not measured.

### Copies of typed text in the window's memory

Each window took a 16-character password and a 27-character message, gave them to the stego core
in an isolated worker, which wrote the message into a photo and read it back, showed the message
read, and cleared both fields. After each stage the window searched its own readable memory for
the two texts, whole and by their first six characters.

| Window and fields             | While typed        | After the photo was written | Message read and shown | After both fields were cleared |
| ----------------------------- | ------------------ | --------------------------- | ---------------------- | ------------------------------ |
| egui 0.38, its own fields     | password 2, text 3 | 2 and 3                     | 2 and 4                | 1 and 1                        |
| egui 0.38, fields of our own  | 0 and 0            | 0 and 0                     | 0 and 0                | 0 and 0                        |
| Slint 1.19, its own fields    | 2 and 2            | 2 and 2                     | 2 and 1                | 0 and 0                        |
| Slint 1.19, fields of our own | 0 and 1            | 0 and 1                     | 0 and 1                | 0 and 0                        |

Fields of our own keep the text in protected memory, which this search cannot read, and take keys
from the toolkit's events one at a time. The one copy in Slint's case is the text it was given to
show; a password is shown as dots alone. egui's own field still held one copy after it was
cleared, probably in its undo history (`TextEditUndoer` holds strings); that was not confirmed.

What the search does not show: it finds only runs of six characters or more, so single characters,
such as each key event's text, and other encodings are not seen. Text shown on screen exists in a
toolkit's layout data in some form: egui keeps each glyph with its character and position, from
which the text can be put back together, so "no copy found" means no run of characters, not no
trace. Where a toolkit field lets text be selected, the selection can reach the system: Slint's
`TextInput` copies a selection to the primary selection, from which any program can paste it.
Secret fields therefore allow no selection and no copy.

### The protected window

In the final prototype the window process made itself non-dumpable and forked before any window,
ran in a group allowed no swap, started the core's worker, which confirmed every protection it
was asked for, and isolated itself once the window was up. A parent process, which Yama's rule lets
read its children, tried every quarter of a second to read the window's, the launcher's and the
worker's memory:

| Way of reading                                    | Result, from the first attempt to the end |
| ------------------------------------------------- | ----------------------------------------- |
| `/proc/PID/mem` opened as early as possible, kept | Refused                                   |
| `/proc/PID/mem` opened anew                       | Refused                                   |
| `process_vm_readv`                                | Refused                                   |
| `ptrace` (seize)                                  | Refused                                   |

Swap was forbidden for the group, and the window's `VmSwap` read 0 kB at each stage; a key pressed before the protections were confirmed was
not taken; the message read back was the one typed. Once isolated, the window could not read its
own memory either, so the copies inside it were counted in an earlier run of the same window
without the early fork.

Drawing through the GPU (Slint's FemtoVG renderer on OpenGL, Mesa) crashed with a segmentation
fault after isolation, with the message `failed to signal syncobj` in the first run's error
output, which was not kept; the cause was not traced.
Slint's software renderer worked, and redrew the whole 1440 × 900 window 50 to 60 times a second
while the selected photo, and so the large preview, changed and a table of 40 photos scrolled.

An isolated window can open neither files nor the system's file dialogs, which reach the desktop
over D-Bus: a separate process of the program's chooses and opens files and hands the window their
descriptors.

## The candidates

Checked on 2026-12-08 against each project's own documentation, licence files and, for egui and
Slint, their source. "In the isolated window" says what was measured; other entries come from the
documentation alone.

| Toolkit                                            | How it draws                                                                      | In the isolated window                               | Desktop                    | Phones                                                         | Licence                                         |
| -------------------------------------------------- | --------------------------------------------------------------------------------- | ---------------------------------------------------- | -------------------------- | -------------------------------------------------------------- | ----------------------------------------------- |
| Slint 1.19                                         | Its own scene: software, FemtoVG (OpenGL, or wgpu), Skia, Vello (experimental)    | Software renderer works; FemtoVG on OpenGL crashed   | Linux, Windows, macOS      | Android and iOS through Skia                                   | GPL-3.0, royalty-free with attribution, or paid |
| egui 0.38 (eframe)                                 | Each frame from the program's data; OpenGL or wgpu                                | Not run isolated                                     | Linux, Windows, macOS, web | Not checked                                                    | MIT or Apache-2.0                               |
| Tauri 2                                            | The system's web view: WebView2, WKWebView, WebKitGTK                             | Not tried: the web view runs as processes of its own | Linux, Windows, macOS      | Not checked                                                    | Not checked                                     |
| Iced                                               | wgpu, with tiny-skia as a software fallback                                       | Not tried                                            | Linux, Windows, macOS, web | Not listed                                                     | MIT                                             |
| GPUI with GPUI Kit                                 | GPU-accelerated; its README names Metal on macOS, other backends not stated       | Not tried                                            | Linux, Windows, macOS      | GPUI Kit calls it experimental                                 | GPUI Kit: Apache-2.0; GPUI's not checked        |
| Makepad                                            | GPU-accelerated: Metal, DirectX 11, OpenGL, WebGL; no software renderer mentioned | Not tried                                            | Linux, Windows, macOS, web | Toolchains for Android and iOS documented; maturity not stated | MIT                                             |
| Freya                                              | Skia: Vulkan, OpenGL, Metal, or software                                          | Not tried                                            | Linux, Windows, macOS      | Android experimental; iOS not listed                           | MIT                                             |
| Qt Quick from Rust (CXX-Qt, or Qt Bridge for Rust) | Qt's scene graph on a GPU, or its software adaptation                             | Not tried                                            | Linux, Windows, macOS      | Not checked                                                    | Not checked; Qt Bridge for Rust is in beta      |
| Dioxus 0.7                                         | The system's web view on the desktop                                              | Not tried                                            | Linux, Windows, macOS      | A mobile guide exists                                          | Not checked                                     |

Floem, Vizia, GTK 4 with Relm4, Xilem with Masonry and Ribir were read about and set aside: each
is desktop-first or not yet stable, and none showed something the candidates above lack for this
window.

### What tells the candidates apart here

1. **Whether the window can run inside the protected process.** Only a renderer that works there
   can be used; in the prototype only software drawing did. Iced and Freya have software
   renderers and could pass the same test; the documentation of GPUI and Makepad names GPU
   interfaces and no software renderer, so they would be tried with a software graphics driver,
   such as Mesa's.
2. **Where the secret text goes.** A web view holds the page's text in a browser engine, not in
   the program's own memory: Tauri starts web view processes that use the system's web view
   library, and its documentation asks for no secrets in the web page. How those processes are laid
   out on Windows and macOS, and whether a program can protect them, was not checked. A native toolkit holds the text inside the program's
   process, which the program can protect as a whole.
3. **The look.** Every candidate can be given a theme of its own; Slint drew the mockup's look in
   the prototype. Web pages offer the most effects; Slint's software renderer lacks some (below).
4. **Platforms and licence.** Desktop first, phones later with protections of their own.

The amount of C and C++ in a process is a secondary sign, not a measure of protection: a
process's protection against swap, dumps and other readers covers its memory whatever language
wrote it, and Rust code keeps copies of strings too.

### Tauri and Slint side by side

|                           | Tauri                                                                 | Slint                                                             |
| ------------------------- | --------------------------------------------------------------------- | ----------------------------------------------------------------- |
| Look                      | The most freedom: everything CSS offers; the HTML mockup carries over | Gradients, shadows, its own components; the mockup is drawn again |
| Same look on every system | No: a different web engine on each                                    | Yes: Slint draws everything itself                                |
| Where secret text lives   | The browser engine's memory, in its own processes                     | The program's process, protected as a whole                       |
| Language                  | Rust, and HTML, CSS and JavaScript for the page                       | Rust                                                              |
| Maturity                  | Older and more widely used                                            | Younger, actively developed                                       |

## Why Slint

- It is the one candidate seen running in the protected window: non-dumpable from birth, without
  swap, isolated, unreadable to every way tried from outside.
- Its software renderer is fast enough for the main window and needs no GPU.
- Secret fields of our own fit it: its focus scope hands each key to the program, which keeps the
  text in protected memory; a password is never a Slint string.
- It drew the mockup's dark look, with a table of thumbnails, a large preview and the passport.
- On the desktop its software build draws without a C++ library; its Linux dependencies still
  include bindings to system C libraries, such as fontconfig for fonts and xkbcommon for the
  keyboard.
- Its royalty-free licence allows a desktop or phone program, with Slint's `AboutSlint` widget in
  the program's About screen or its badge on the public page the program is downloaded from.

## Costs and open checks

- **The software renderer's limits**, as Slint documents them: no rotation or scaling, no
  `inner-shadow-*`, and text "limited to western scripts". Its source also has no backdrop blur,
  which the FemtoVG and Skia renderers implement. Cyrillic, other scripts and right-to-left text must be checked before the window is
  translated; a viewer that rotates photos rotates their pixels itself.
- **Shown secret text is a string of Slint's**, inside the protected process; the program's
  zeroing allocator is expected to wipe it once it is dropped, which was not verified.
- **The GPU crash under isolation** is not explained; a trace, or Mesa's software drivers, would
  tell whether the GPU renderers can be used.
- **The real keyboard path** (Wayland or X11, the keyboard layout library, input methods),
  accessibility, and the clipboard, are not measured yet.
- **Windows and macOS** need protections of their own, and the same outside test.
- **Phones**: Slint draws with Skia there; each system's sandbox, keyboard, clipboard and
  app-switcher preview need their own design.

## Sources

Checked on 2026-12-08:

- Slint: [backends and renderers](https://docs.slint.dev/latest/docs/slint/guide/backends-and-renderers/backends_and_renderers/),
  [Android](https://docs.slint.dev/latest/docs/slint/guide/platforms/mobile/android/),
  [iOS](https://docs.slint.dev/latest/docs/slint/guide/platforms/mobile/ios/), the licence files in
  the `slint` 1.19.1 crate (`LICENSES/LicenseRef-Slint-Royalty-free-2.0.md`), and its source
  (`i-slint-core` `items/text.rs` for the primary selection, `i-slint-renderer-femtovg` for the
  backdrop blur).
- egui 0.38 and epaint 0.38 source: `TextEditUndoer`, `Event::Text`, `Galley::job`.
- Tauri: [process model](https://v2.tauri.app/concept/process-model/).
- Iced: [repository README](https://github.com/iced-rs/iced).
- GPUI: [README](https://github.com/zed-industries/zed/blob/main/crates/gpui/README.md); GPUI Kit:
  [repository](https://github.com/longbridge/gpui-kit), [mobile](https://gpui-kit.com/docs/mobile/).
- Makepad: [repository](https://github.com/makepad/makepad).
- Freya: [platforms](https://docs.rs/freya/latest/freya/_docs/platforms/index.html).
- Qt: [software adaptation](https://doc.qt.io/qt-6/qtquick-visualcanvas-adaptations-software.html),
  [Qt Bridge for Rust 0.3](https://www.qt.io/blog/qt-bridge-for-rust-0.3-cxx-qt-compatibility-and-soundness).
- Dioxus: [desktop guide](https://dioxuslabs.com/learn/0.7/guides/platforms/desktop/).
