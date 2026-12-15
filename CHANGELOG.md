# Changelog

All notable changes to Sussurro are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [1.0.1] - 2026-12-15

### Changed

- New app icon: a white disc with a quiet wave through it ("Calm"). It turns red in the tray while you talk.
- Refreshed window: lists and forms sit on rounded cards, the sidebar has icons, fields are a little roomier.

### Fixed

- New versions now show up within minutes: Sussurro checks every 30 minutes and each time you open the window, instead of once a day.
- The Home page now scrolls when your recent dictations don't fit.
- The microphone level in Settings now moves when you speak. It used to reset itself every frame and stayed empty.

## [1.0.0] - 2026-12-15

First public release.

### Added

- Push-to-talk dictation in any app: hold the talk key, speak, let go, and the text appears where your cursor is.
- Three talk keys to choose from: Left Ctrl + Win (default), Right Ctrl or Caps Lock. Esc cancels a dictation.
- Fully local speech recognition with Whisper large-v3-turbo via whisper.cpp, on the GPU through Vulkan with an automatic CPU fallback.
- English and European Portuguese, picked automatically for each dictation or fixed in Settings.
- Text is pasted and your clipboard is put back afterwards. A typing mode is available for apps that block pasting.
- A small pill above the taskbar shows that Sussurro is listening, with live sound bars.
- Dictionary for names and uncommon words, spelled the way you want them.
- Snippets: say a short phrase and Sussurro inserts the full text.
- History of everything you dictated, with search and copy. Can be turned off.
- Stats on the home screen: words today, this week and in total, speaking speed and time saved compared with typing.
- Microphone picker with a live level check.
- Start with Windows option; Sussurro runs quietly in the tray.
- Self-install to `%LOCALAPPDATA%\Programs\Sussurro` with a Start menu entry, and `sussurro --uninstall` (add `--purge` to also remove your data) to remove it.
- Update check once a day against GitHub Releases; new versions are installed only when you accept, after a SHA-256 check.
- Light and dark appearance, following the Windows setting.
- `sussurro bench <wav>` command for measuring transcription speed.

[Unreleased]: https://github.com/DiogoSalvador09/sussurro/compare/v1.0.1...HEAD
[1.0.1]: https://github.com/DiogoSalvador09/sussurro/compare/v1.0.0...v1.0.1
[1.0.0]: https://github.com/DiogoSalvador09/sussurro/releases/tag/v1.0.0
