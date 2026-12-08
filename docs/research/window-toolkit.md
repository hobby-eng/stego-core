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

Why Slint and not another Rust toolkit is set out under [Why Slint](#why-slint).

## What the window has to do

- Take passwords and secret text without leaving them where other programs, swap or a crash dump
  can reach them.
- Show many photos at once: a table with thumbnails, a large preview, tiles.
- Look the way the approved mockup does: a dark theme of its own, and a light one.
- Offer a simple and an advanced mode, the advanced one with a passport of every setting in force.
- Run on Linux, Windows and macOS first; Android and iOS later; other languages later.

## The Rust toolkits

Only toolkits whose interface is written in Rust are compared. Each was checked on 2026-12-08
against its own documentation, README or licence file; egui and Slint also against their source.
"Tried in the protected window" says what was measured here; everything else comes from the
project's own pages, and what they do not state is marked "not stated".

| Toolkit            | How it draws                                                   | Software drawing                  | Tried in the protected window               | Phones                                        | Stability                                 | Licence                                         |
| ------------------ | -------------------------------------------------------------- | --------------------------------- | ------------------------------------------- | --------------------------------------------- | ----------------------------------------- | ----------------------------------------------- |
| Slint 1.19         | Software, FemtoVG (OpenGL or wgpu), Skia, Vello (experimental) | Yes, a renderer of its own        | Yes: software drawing works, OpenGL crashed | Android and iOS, documented, through Skia     | 1.x                                       | GPL-3.0, royalty-free with attribution, or paid |
| egui 0.38 (eframe) | wgpu or OpenGL                                                 | Not stated                        | No                                          | Android (eframe)                              | 0.x                                       | MIT or Apache-2.0                               |
| Iced               | wgpu; tiny-skia as a software fallback                         | Yes, as a fallback                | No                                          | Not listed                                    | "Currently experimental software"         | MIT                                             |
| Freya              | Skia: Vulkan, OpenGL, Metal, software                          | Yes; a build without GPU backends | No                                          | Android "highly experimental"; iOS not listed | 0.x                                       | MIT                                             |
| Floem              | wgpu (vger or Vello) or Skia                                   | Yes: tiny-skia when no GPU        | No                                          | Not listed                                    | "Still maturing", breaking changes to 1.0 | MIT                                             |
| GPUI with GPUI Kit | GPU-accelerated; the README names Metal on macOS               | Not stated                        | No                                          | GPUI Kit: "experimental"                      | Pre-1.0, "often breaking changes"         | GPUI Kit Apache-2.0; GPUI's not checked         |
| Makepad            | Metal, DirectX 11, OpenGL, WebGL                               | Not stated                        | No                                          | Toolchains for Android and iOS documented     | Not stated                                | MIT                                             |
| Vizia              | Skia                                                           | Not stated                        | No                                          | Not listed                                    | Not stated                                | MIT                                             |
| Xilem with Masonry | Vello and wgpu                                                 | Not stated                        | No                                          | Not stated                                    | "Experimental"                            | Apache-2.0                                      |
| Ribir              | wgpu                                                           | Not stated                        | No                                          | iOS and Android "not yet"                     | Widgets "in a rough stage", API unstable  | MIT                                             |
| Relm4 (GTK 4)      | GTK 4, a C library, through gtk4-rs                            | Not checked                       | No                                          | Not checked                                   | Not checked                               | Apache-2.0 or MIT                               |
| Dioxus 0.7         | On the desktop, the system's web view                          | Not applicable                    | No                                          | A mobile guide exists                         | Not checked                               | Not checked                                     |

### Each toolkit's strengths and weaknesses for this window

**Slint 1.19**

- For: it ran in the protected window, drawing in software, and redrew the whole 1440 × 900 window
  50 to 60 times a second; its own design language and components drew the mockup's look in
  three themes; secret fields of our own fit it, as its focus scope hands each key to the program;
  it has a stable 1.x API, several renderers, and documented paths to Android and iOS; its
  software renderer drew a line in seven languages and six scripts correctly in a test here,
  Hebrew and Arabic among them.
- Against: its licence is not MIT or Apache-2.0 (GPL-3.0, royalty-free with attribution, or
  paid); its software renderer has no rotation or scaling and no `inner-shadow-*`, and its source
  has no backdrop blur; on phones it draws through Skia, a C++ library; its standard `TextInput`
  copies a selection to the system's primary selection; its OpenGL renderer crashed in the
  protected window.

**egui 0.38**

- For: MIT or Apache-2.0; immediate mode, so a field of our own reads the events directly, and
  in a prototype such a field left no run of the typed text in memory; eframe runs on Linux,
  Windows, macOS, the web and Android.
- Against: eframe draws through wgpu or OpenGL and states no software renderer, so it would need a
  software graphics driver to be tried in the protected window; its own text field keeps strings
  in its undo history type; shown text stays in its layout data as glyphs with their positions;
  a designed look is drawn in code rather than in a declarative design language.

**Iced**

- For: MIT; built-in widgets and widgets of one's own; a software renderer (tiny-skia) as a
  fallback, so it could be tried in the protected window.
- Against: it calls itself "currently experimental software"; phones are not listed.

**Freya**

- For: MIT; Skia with a software renderer, and a build without any GPU backend.
- Against: Skia is C++; Android is "highly experimental", the web experimental, iOS not listed.

**Floem**

- For: MIT; renders with wgpu or Skia and falls back to tiny-skia on the CPU.
- Against: "still maturing", with breaking changes on the way to 1.0; it lists only Windows, macOS
  and Linux.

**GPUI with GPUI Kit**

- For: GPUI Kit brings 75 and more components, among them data tables with virtual scrolling and
  resizable columns, and themes; GPUI is developed with the Zed editor.
- Against: GPU-accelerated, with no software renderer stated; pre-1.0 with "often breaking
  changes"; GPUI Kit's mobile support is "experimental".

**Makepad**

- For: MIT; a design language of its own; toolchains for Android and iOS are documented.
- Against: it names GPU interfaces only (Metal, DirectX 11, OpenGL, WebGL), no software renderer;
  its own design language and build tool to learn.

**Vizia**

- For: MIT; stylesheets with hot reloading.
- Against: it lists only Windows, Linux and macOS; it draws with Skia (C++); no software
  renderer stated.

**Xilem with Masonry**

- For: Apache-2.0; a reactive architecture.
- Against: "experimental"; Vello and wgpu, no software renderer stated.

**Ribir**

- For: MIT; aims at many platforms from one code base.
- Against: its widgets are "in a rough stage" and its API is not stable; iOS and Android are "not
  yet"; wgpu, no software renderer stated.

**Relm4 (GTK 4)**

- For: an idiomatic Rust layer over gtk4-rs, with GTK 4 and libadwaita.
- Against: GTK 4 is a C library; how it keeps a widget's text, and whether the program's
  zeroing allocator reaches it, was not checked.

**Dioxus 0.7**

- For: components written in Rust; a mobile guide.
- Against: on the desktop it draws through the system's web view (wry), so the page's text sits in
  a browser engine; a native renderer (Blitz) is only planned.

## Why Slint

Against the other Rust toolkits, Slint is the one that meets all of the window's needs at once:

1. **It runs inside the protected process, measured.** Only a renderer that works there can be
   used, and Slint's software renderer did, at 50 to 60 full frames a second. Iced, Freya and
   Floem have software renderers too, but none was tried; egui, GPUI, Makepad, Vizia, Xilem and
   Ribir state no software renderer and would need a software graphics driver to be tried at all.
2. **It is the most settled.** Slint has a 1.x API. Iced calls itself experimental, Xilem
   experimental, Floem still maturing, GPUI pre-1.0 with often breaking changes, Ribir's widgets
   rough; egui and Freya are 0.x.
3. **It has the widest reach of platforms.** Desktop, and documented paths to Android and iOS.
   Iced, Floem and Vizia list no phones, Freya's Android is highly experimental, GPUI Kit's
   mobile experimental; only egui (Android) and Makepad (Android and iOS toolchains) come near.
4. **It draws the look the program needs.** Its design language and components drew the
   approved mockup in three themes, with thumbnails, a large preview and a passport, without
   drawing each widget by hand.
5. **Secret fields fit it.** Its focus scope hands each key to the program, which keeps the text
   in protected memory; a password is never a Slint string.
6. **Other languages draw right.** Its software renderer drew a line in seven languages and six
   scripts correctly here, right-to-left ones included.

What it costs: a licence that asks for attribution, the software renderer's missing effects, Skia
on phones, and a GPU path that does not run in the protected window. These are listed with the
open checks below.

## What the prototypes measured

The prototypes were throwaway programs, not kept in this repository. They ran on one laptop:
Ubuntu with Linux 7.0, GNOME on Wayland, an Intel Core i7-1260P, the root file system on LUKS, and
Yama's `ptrace_scope` at 1, which lets a process read the memory of its descendants only. Keys were
handed to Slint's event queue one character at a time, as a window system hands them over; the
real keyboard path through Wayland was not measured.

### Copies of typed text in the window's memory

The window took a 16-character password and a 27-character message, gave them to the stego core
in an isolated worker, which wrote the message into a photo and read it back, showed the message
read, and cleared both fields. After each stage the window searched its own readable memory for
the two texts, whole and by their first six characters.

| Slint 1.19 fields | While typed        | After the photo was written | Message read and shown | After both fields were cleared |
| ----------------- | ------------------ | --------------------------- | ---------------------- | ------------------------------ |
| Slint's own       | password 2, text 2 | 2 and 2                     | 2 and 1                | 0 and 0                        |
| Fields of our own | 0 and 1            | 0 and 1                     | 0 and 1                | 0 and 0                        |

Fields of our own keep the text in protected memory, which this search cannot read, and take keys
one at a time. The one copy is the text Slint was given to show; a password is shown as dots
alone. The search finds only runs of six characters or more, so single characters, such as each
key event's text, and other encodings are not seen, and shown text exists in Slint's layout data
in some form. A selection in Slint's own `TextInput` reaches the system's primary selection, from
which any program can paste it; secret fields therefore allow no selection and no copy.

### The protected window

The window process made itself non-dumpable and forked before any window, ran in a group allowed
no swap, started the core's worker, which confirmed every protection it was asked for, and
isolated itself once the window was up. A parent process, which Yama's rule lets read its
children, tried every quarter of a second to read the window's, the launcher's and the worker's
memory:

| Way of reading                                    | Result, from the first attempt to the end |
| ------------------------------------------------- | ----------------------------------------- |
| `/proc/PID/mem` opened as early as possible, kept | Refused                                   |
| `/proc/PID/mem` opened anew                       | Refused                                   |
| `process_vm_readv`                                | Refused                                   |
| `ptrace` (seize)                                  | Refused                                   |

Swap was forbidden for the group, and the window's `VmSwap` read 0 kB at each stage; a key
pressed before the protections were confirmed was not taken; the message read back was the one
typed. Once isolated, the window could not read its own memory either, so the copies above were
counted in an earlier run of the same window without the early fork.

Drawing through the GPU (Slint's FemtoVG renderer on OpenGL, Mesa) crashed with a segmentation
fault after isolation, with the message `failed to signal syncobj` in the first run's error
output, which was not kept; the cause was not traced. The software renderer worked, and redrew the
whole window 50 to 60 times a second while the selected photo, and so the large preview, changed
and a table of 40 photos scrolled.

An isolated window can open neither files nor the system's file dialogs, which reach the desktop
over D-Bus: a separate process of the program's chooses and opens files and hands the window their
descriptors.

### Other scripts

Slint's documentation says its software renderer's text is "limited to western scripts". Drawn
into a buffer here with the system's Noto fonts, a line of Russian (with ё), Greek, Chinese,
Japanese (kanji only, no kana), Hebrew, Arabic and Hindi came out shaped and ordered correctly,
as far as the image's resolution shows: Hebrew and Arabic right
to left, Arabic letters joined, the Devanagari vowel sign before its consonant. Typing in these
scripts, input methods, a window laid out right to left, and the renderer's line-by-line mode
were not tested.

## Costs and open checks

- **The software renderer's limits**, as Slint documents them: no rotation or scaling and no
  `inner-shadow-*`; its source also has no backdrop blur, which the FemtoVG and Skia renderers
  implement. A viewer that rotates photos rotates their pixels itself.
- **Languages**: typing in other scripts, input methods and right-to-left layouts are still to be
  tried, and the fonts each language needs have to ship with the program on Windows and macOS.
- **Shown secret text is a string of Slint's**, inside the protected process; the program's
  zeroing allocator is expected to wipe it once it is dropped, which was not verified.
- **The GPU crash under isolation** is not explained; a trace, or Mesa's software drivers, would
  tell whether the GPU renderers can be used.
- **The real keyboard path** (Wayland or X11, the keyboard layout library), accessibility and the
  clipboard are not measured yet.
- **Windows and macOS** need protections of their own, and the same outside test.
- **Phones**: Slint draws with Skia there; each system's sandbox, keyboard, clipboard and
  app-switcher preview need their own design.
- **The licence**: the royalty-free licence asks for Slint's `AboutSlint` widget in the program's
  About screen or its badge on the public page the program is downloaded from.

## Sources

Checked on 2026-12-08:

- Slint: [backends and renderers](https://docs.slint.dev/latest/docs/slint/guide/backends-and-renderers/backends_and_renderers/),
  [Android](https://docs.slint.dev/latest/docs/slint/guide/platforms/mobile/android/),
  [iOS](https://docs.slint.dev/latest/docs/slint/guide/platforms/mobile/ios/), the licence files in
  the `slint` 1.19.1 crate (`LICENSES/LicenseRef-Slint-Royalty-free-2.0.md`), and its source
  (`i-slint-core` `items/text.rs` for the primary selection, `i-slint-renderer-femtovg` for the
  backdrop blur).
- egui: [repository](https://github.com/emilk/egui); egui 0.38 and epaint 0.38 source:
  `TextEditUndoer`, `Event::Text`, `Galley::job`.
- Iced: [repository](https://github.com/iced-rs/iced).
- Freya: [platforms](https://docs.rs/freya/latest/freya/_docs/platforms/index.html),
  [repository](https://github.com/freya-rs/freya).
- Floem: [repository](https://github.com/lapce/floem).
- GPUI: [README](https://github.com/zed-industries/zed/blob/main/crates/gpui/README.md); GPUI Kit:
  [repository](https://github.com/longbridge/gpui-kit), [mobile](https://gpui-kit.com/docs/mobile/).
- Makepad: [repository](https://github.com/makepad/makepad).
- Vizia: [repository](https://github.com/vizia/vizia).
- Xilem: [repository](https://github.com/linebender/xilem).
- Ribir: [repository](https://github.com/RibirX/Ribir).
- Relm4: [repository](https://github.com/Relm4/Relm4).
- Dioxus: [desktop guide](https://dioxuslabs.com/learn/0.7/guides/platforms/desktop/).
