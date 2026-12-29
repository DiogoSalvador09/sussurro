<div align="center">

<img src="assets/icon-256.png" width="120" height="120" alt="Sussurro icon">

# Sussurro

**Private push-to-talk dictation for Windows that runs entirely on your PC.**

[![Latest release](https://img.shields.io/github/v/release/DiogoSalvador09/sussurro?style=flat-square&color=111111&label=release)](https://github.com/DiogoSalvador09/sussurro/releases/latest)
[![License: MIT](https://img.shields.io/badge/license-MIT-111111?style=flat-square)](LICENSE)
[![Platform: Windows 10/11](https://img.shields.io/badge/platform-Windows%2010%20%7C%2011-111111?style=flat-square)](#requirements)
[![Built with Rust](https://img.shields.io/badge/built%20with-Rust-111111?style=flat-square&logo=rust&logoColor=white)](https://www.rust-lang.org)

<br>

<img src="docs/screenshots/home-dark-v200.png" width="820" alt="Sussurro home screen in dark mode">

<br><br>

### [Download Sussurro for Windows](https://github.com/DiogoSalvador09/sussurro/releases/latest)

Free and open source. One file, no account, no sign-up.

</div>

<br>

Hold a key, say what you want to write, let go. Sussurro turns your speech into text and puts it where your cursor is, in any app: email, chat, documents, code editors, the browser. The speech model runs on your own processor, so nothing you say ever leaves your computer.

## Contents

- [Why Sussurro](#why-sussurro)
- [Features](#features)
- [How it works](#how-it-works)
- [Speed](#speed)
- [Requirements](#requirements)
- [Install](#install)
- [Usage](#usage)
- [Privacy](#privacy)
- [Build from source](#build-from-source)
- [Uninstall](#uninstall)
- [Credits](#credits)
- [License](#license)

## Why Sussurro

- **Local.** Your voice is processed on your PC. No audio or text is sent anywhere.
- **Free.** No subscription, no word limits, no trial. MIT licensed.
- **No account.** Download, run, talk. There is nothing to sign in to.
- **Fast on any PC.** The TinyASR speech model is a 38 MB download and runs on your processor, no graphics card needed. A typical sentence is ready about as soon as you let go of the key.

## Features

| | |
|---|---|
| **Hold to talk, anywhere** | Works in every app that accepts text. While you talk, a small pill above the taskbar opens from the Sussurro logo, and its bars move with your voice. You can keep the logo on screen between dictations: hold the mouse on it to talk, right-click it to paste your last transcript again. |
| **English and European Portuguese** | Picks the language automatically for each dictation, or set one in Settings. Portuguese is always written the European way. |
| **Dictionary that learns** | Names, slang and uncommon words, spelled exactly the way you want them. Fix a misheard word right after dictating and Sussurro adds it by itself. |
| **Fix from History** | Click any word in a past dictation, type the right spelling, and it goes into your Dictionary. |
| **Writing style per app** | Formal, Casual or Very casual, set separately for chats, work chat, email and everything else. Sussurro sees which app or site you're in. |
| **Snippets** | Say a short phrase and Sussurro inserts the full text: an address, a sign-off, a link. |
| **History with search** | Find and copy anything you dictated before. Can be turned off. |
| **Hands-free** | Double-tap the talk key to keep recording without holding it; tap once more to stop. |
| **Start and stop sounds** | An optional soft tap when Sussurro starts and stops listening. |
| **Mutes other audio** | Apps that are playing go quiet while you talk and come back when you stop. Apps you muted yourself stay muted. |
| **Leave out filler words** | Drops um, uh and hum, and like, you know and tipo when they're only filler, in English and Portuguese. Only removes words, never rewrites them. |
| **Free memory when idle** | After 10 minutes without dictating, the speech model leaves memory. It loads again when you press the talk key, while you talk. |
| **Smart spacing and capitals** | Reads the text around your cursor: adds a space only when needed, starts lowercase mid-sentence, and skips the full stop if the sentence carries on. Stop mid-sentence and talk again within 20 s, and it picks up where you left off, even in a terminal. |
| **Stutters written once** | Say the same words twice by accident ("is it, is it possible") and they're written once. Repeats you mean, like "No, no", stay. |
| **Your look, your language** | Light, dark or follow Windows. The window comes in English or Portuguese (Portugal). Keyboard shortcuts for every page. |
| **Insights** | Time saved compared with typing, a calendar of every day you dictated, your streak, where you talk and your speed over time. |
| **Microphone picker** | Choose any input device and check its level live. |
| **Start with Windows** | Runs quietly in the tray after you sign in. |
| **Updates** | Tells you when a new version is out and installs it only when you say yes, after checking its SHA-256. |

<p align="center">
  <img src="docs/screenshots/pill-demo-v161.gif" width="560" alt="The pill: the round logo opens, its bars move while you talk, it writes, then folds back into the logo">
  <br><sub>The logo opens into the pill while you talk, then folds back.</sub>
</p>

<table>
  <tr>
    <td width="50%"><img src="docs/screenshots/insights-dark-v200.png" alt="Insights: time saved, a calendar of every day you dictated, where you talk and your speed"></td>
    <td width="50%"><img src="docs/screenshots/history-fix-light-v200.png" alt="History: click a word to fix how it is spelled"><br><br><img src="docs/screenshots/dictionary-light-v200.png" alt="Dictionary with a learned word"></td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/style-dark-v200.png" alt="Style page: Formal, Casual or Very casual for each kind of app"></td>
    <td><img src="docs/screenshots/settings-light-v200.png" alt="Settings page"></td>
  </tr>
  <tr>
    <td colspan="2" align="center"><img src="docs/screenshots/snippets-dark-v200.png" width="50%" alt="Snippets page"></td>
  </tr>
</table>

## How it works

1. You hold the talk key. Sussurro starts recording from your microphone.
2. You let go. The audio goes to [TinyASR](https://github.com/dkaraush/tinyasr), a small speech model running on your processor.
3. Your dictionary and snippets are applied to the text.
4. The text is pasted into the app you are using, and your clipboard is put back the way it was.

```mermaid
flowchart LR
    A[Hold talk key] --> B[Microphone]
    B --> C[TinyASR]
    C --> D[Dictionary and snippets]
    D --> E[Paste into the active app]
    E --> F[Clipboard restored]
```

## Speed

Time from releasing the talk key to having the text, measured with `sussurro bench`.

<!-- BENCH -->
| Speech length | Time to text | Result |
|---|---|---|
| 4 s, Portuguese | 0.09 s | one word off |
| 7 s, English | 0.08 s | word-perfect |
| 12 s, Portuguese | 0.15 s | one word off |
| 2 min 25 s, English | 1.5 s | not scored |

Measured on an AMD Ryzen 7 7800X3D, using four threads and no graphics card. Loading the model takes about 0.2 s.

On harder recordings of real people it got about 20% of words wrong in European Portuguese (mostly short voice commands, some noisy) and 8% in English (mostly audiobook clips), so give longer texts a quick read.
<!-- /BENCH -->

## Requirements

- Windows 10 or 11, 64-bit
- No graphics card needed
- About 50 MB of free disk space for the speech model, downloaded once on first run (38 MB)

## Install

1. Download [`sussurro-windows-x64.exe`](https://github.com/DiogoSalvador09/sussurro/releases/latest) from the latest release.
2. Run it.

Sussurro installs itself to `%LOCALAPPDATA%\Programs\Sussurro` and adds a Start menu entry. No administrator rights are needed. On first run it downloads the speech model, then it is ready.

### "Windows protected your PC"

Sussurro is new and not code-signed, so Windows SmartScreen may show a blue "Windows protected your PC" window the first time you run it. Click **More info**, then **Run anyway**. You only need to do this once.

### Why antivirus software may look twice

To know when you are holding the talk key, Sussurro uses a low-level keyboard hook, which is also something keyloggers use. Sussurro only checks for the talk key and Esc; it does not record or store what you type. The full source code is in this repository, and every release is built from it by [GitHub Actions](.github/workflows/release.yml). Each release includes a `.sha256` file so you can check that your download matches.

## Usage

Hold the talk key, speak, and let go. The text appears where your cursor is.

| Key | Action |
|---|---|
| <kbd>Left Ctrl</kbd> + <kbd>Win</kbd> | Hold to talk (default) |
| Double-tap the talk key | Hands-free: keeps recording until you tap again |
| <kbd>Right Ctrl</kbd> | Hold to talk (optional) |
| <kbd>Caps Lock</kbd> | Hold to talk (optional; Caps Lock then no longer toggles capitals) |
| <kbd>Esc</kbd> | Cancel the current dictation |

Choose the talk key, microphone, language and the rest in **Settings**. Click the tray icon to open the window.

## Privacy

Everything happens on your PC. Sussurro only uses the network for two things:

- **The speech model**, downloaded once from [TinyASR's GitHub repository](https://github.com/dkaraush/tinyasr) on first run.
- **An update check**, every 5 minutes while Sussurro runs (an unchanged answer is a tiny "not modified" reply) and when you open its window, against this repository's [GitHub Releases](https://github.com/DiogoSalvador09/sussurro/releases).

To learn from your corrections, Sussurro reads back the text box it just typed into for a few seconds after a dictation (never password fields or apps running as administrator), keeps only the corrected words, and can be switched off in Settings.

No audio, text, usage data or crash reports are ever sent. Your settings, history, dictionary, snippets and the model are stored in `%LOCALAPPDATA%\sussurro` and never leave your computer. History can be turned off in Settings.

## Build from source

You need:

- [Rust](https://rustup.rs) (stable)
- [Visual Studio Build Tools](https://visualstudio.microsoft.com/downloads/) with the **Desktop development with C++** workload

Then:

```powershell
git clone https://github.com/DiogoSalvador09/sussurro.git
cd sussurro
copy .cargo\config.example.toml .cargo\config.toml
cargo build --release
```

The program is at `target\release\sussurro.exe`.

To measure transcription speed on your machine:

```powershell
.\target\release\sussurro.exe bench path\to\recording.wav
```

## Uninstall

Run this in PowerShell:

```powershell
& "$env:LOCALAPPDATA\Programs\Sussurro\sussurro.exe" --uninstall
```

It stops Sussurro and removes the program, the Start menu entry and the start-with-Windows entry. Your settings, history and the speech model in `%LOCALAPPDATA%\sussurro` are kept, in case you come back. To remove those too:

```powershell
& "$env:LOCALAPPDATA\Programs\Sussurro\sussurro.exe" --uninstall --purge
```

## Credits

Sussurro is built on the work of others:

- [TinyASR](https://github.com/dkaraush/tinyasr) speech recognition library and models by dkaraush (Apache-2.0), with [Silero VAD](https://github.com/snakers4/silero-vad) (MIT); its source is in `vendor/tinyasr`
- [egui / eframe](https://github.com/emilk/egui) for the window (MIT or Apache-2.0)
- [cpal](https://github.com/RustAudio/cpal) for audio capture (Apache-2.0)
- Start and stop sounds: Google's [Material Design product sounds](https://m2.material.io/design/sound/sound-resources.html) (CC BY 4.0), trimmed and turned down; see `assets/sounds/NOTICE`

## License

[MIT](LICENSE)
