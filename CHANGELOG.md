# Changelog

All notable changes to Sussurro are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added
- "What's new" next to the version number at the bottom of the sidebar, so you can open it from any page.

## [2.0.1] - 2026-12-31

### Fixed
- One or two quick words no longer come back as "Nothing heard" when you let go fast. If you let go mid-word on a short press, Sussurro listens up to a quarter of a second longer, so the end of the word isn't cut off.
- Long dictations are ready almost as soon as you let go again: each sentence is written while you talk, and only the last one is left for the end. The text is the same as before.
- Pressing the talk key again right after a dictation no longer misses your first words. The microphone was still busy with the last recording, longer the longer you had talked.

## [2.0.0] - 2026-12-29

### Changed
- New speech model: TinyASR replaces Whisper. It's a 38 MB download instead of 874 MB, runs on the processor of any PC and leaves the graphics card free. A sentence takes about a tenth of a second, with or without a good graphics card. It gets more words wrong than Whisper did, mostly names and technical words; the Dictionary helps with the ones you use often.
- Quiet speech is no longer thrown away as "Nothing heard". The strict check for a voice is gone (the new model doesn't make up words from silence), and if nothing comes out it tries again with the sound turned up.
- The program is about a quarter of its old size.
- Your dictionary is applied after the text is written. It no longer guides the speech model while it listens.

### Removed
- Whisper, and with it two settings that only it needed: Run on (graphics card or processor) and Write while I talk.

## [1.9.0] - 2026-12-28

### Added
- Writing style (the new Style page): Formal, Casual (less punctuation) or Very casual (no capitals either), set separately for chats, work chat, email and everything else. Sussurro sees which app you're in, and which site in a browser (WhatsApp Web, Gmail). English and Portuguese, no AI and no wait. Lists keep their commas, and your dictionary words keep their capitals. Each kind of app shows the logos of the apps it covers, and each card shows a sample message with what changes picked out in orange.

### Changed
- Chats (Discord, WhatsApp, Telegram, Signal, Messenger, Instagram) now start as Casual. Pick Formal on the Style page to keep them as before. Everything else stays Formal.
- Settings is split into five short sections: General, Text, Sound and pill, App and Advanced. Each setting has one short line, with the full explanation behind the small (i).

### Fixed
- The always-on logo no longer stays hidden behind the taskbar or another always-on-top window: it comes back in front within a second.

## [1.8.1] - 2026-12-25

### Fixed
- Questions get their question mark more often: when your voice goes up at the end ("My build uses the AI?"), and when the sentence is worded as a question. English and Portuguese.

## [1.8.0] - 2026-12-25

### Added
- Leave out filler words (Settings, on by default): um, uh and hum go, and like, you know, tipo, sabes and pronto when they're only filler. English and Portuguese, no AI and no wait. It only removes words, never changes them.
- Free memory when idle (Settings › Speech engine, on by default): after 10 minutes without dictating the speech model leaves memory, about 1.2 GB on the graphics card. It loads again when you press the talk key, while you talk. Closing the window frees it straight away, and opening the window loads it.
- Drag the pill anywhere. It snaps to the middle of the screen, to the sides and to its usual spot, with the screen softly blurred while you drag, and stays there after a restart. Holding it still to talk works as before.

### Fixed
- Dictating into a browser's address bar keeps the space between words. The address bar strips the spaces around anything pasted, so they are typed now.
- Clicking somewhere else in the text within 20 s of a dictation no longer makes the next one behave as if the cursor hadn't moved (missing space after, or a letter deleted).

## [1.7.0] - 2026-12-17

### Added
- Custom talk key: Settings › Talk key › Custom, then hold any combination (for example Ctrl + Shift + Space, F8 or Right Alt) and let go. It works like the built-in keys, including the double-tap for hands-free. Esc cancels the recording. A key that types (a letter, Space) needs Ctrl, Alt or Win with it, so you can still type it.

### Changed
- The always-on logo stays on screen during full-screen games and videos (it used to hide).

### Fixed
- Right Alt (AltGr) no longer counts as Left Ctrl for the talk key.

## [1.6.12] - 2026-12-17

### Changed
- The tray icon's right-click menu is now a plain Windows menu with just Open Sussurro, Hide for 1 hour and Quit. It follows the dark or light Windows theme.
- The tray icon no longer shows a red dot while you speak.

## [1.6.11] - 2026-12-17

### Fixed
- Right-clicking the tray icon opens the menu again. It used to open and close at once, and it also closed straight away when the icon sat in the hidden-icons popup.

## [1.6.10] - 2026-12-17

### Fixed
- Quit (from the tray icon or the pill) now also closes the Sussurro window, instead of leaving it open saying "Sussurro is off".

## [1.6.9] - 2026-12-17

### Added
- Quit in the pill's right-click menu.

### Fixed
- Learning from corrections no longer turns a real word into an automatic replacement. Correcting "security" to a project name once used to replace "security" in every later dictation; now a misheard word that is in the Windows English or Portuguese dictionary is never replaced, and only the new spelling is learned.

## [1.6.8] - 2026-12-16

### Fixed
- A dictation cut short (a key pressed by accident, a popup taking the mouse while you hold the logo, the screen locking) is no longer lost: if you talked for a second or more, it is written and saved to history ("Saved to history"), without pasting.

## [1.6.7] - 2026-12-16

### Fixed
- Smart spacing now works in terminals too: dictating right after a word adds the space in front. Capitals and full stops are left as spoken there.

## [1.6.6] - 2026-12-16

### Changed
- "More accurate" is now how every dictation works: Sussurro weighs five possible sentences and keeps the best one. The Experimental section in Settings is gone.

## [1.8.0] - 2026-12-25

## [1.6.5] - 2026-12-16

### Changed

- The window opens about twice as fast (about 0.26 s instead of 0.54 s) and uses about half the memory: it starts one graphics system (OpenGL) instead of three. If OpenGL doesn't start on a PC, it uses DirectX 12.
- Opening the window plays a short zoom: the contents grow from 96% to full size while fading in. It also plays when the window comes back from being minimised.

### Fixed

- The window's position is saved the moment it's closed, so closing it right after moving it no longer loses the new spot.

## [1.6.4] - 2026-12-16

### Changed

- With two or more screens, the always-on logo moves to the screen you're using the moment you switch, instead of up to a second later. It also hides at once when a full-screen game or video comes to the front.

## [1.6.3] - 2026-12-16

### Fixed

- After maximising and restoring the window, the sidebar could show in two greys. Windows dropped the Mica backdrop from part of the window; the window is now drawn solid, in the same grey.

### Added

- The window opens where you left it, at the same size (or maximised, if it was). If that screen is gone, it opens in the default spot.

## [1.6.2] - 2026-12-16

### Added

- Stutters are written once: the same one to three words said twice in a row ("is it, is it possible", "for for") come out as "is it possible", "for". Repeats people mean ("No, no", "Ok, ok", "muito muito") and normal grammar ("If I click it, it does nothing") are left alone. No AI, no delay.

## [1.6.1] - 2026-12-16

### Changed

- The pill animates at your screen's refresh rate (60, 144, 240 Hz and so on), and only while something moves.
- Holding the mouse on the always-on logo works like the talk key: talk while it's held, let go to write.
- The always-on logo now has the real icon's proportions: a smaller white disc and an even S cut.
- The pill's dark glass is smoky grey and more see-through, with a faint light edge, so it reads as glass on any background.

## [1.6.0] - 2026-12-16

### Added

- Optional always-on logo above the taskbar: Settings, Keep the pill on screen (off by default). Click it to talk hands-free. It hides during full-screen games and videos.
- Right-click the logo for a short menu: Paste last transcript, Transcript history and Hide for 1 hour.
- Menus fade and slide in instead of popping up.

### Changed

- While you talk, the pill shows five small bars that move with your voice, instead of dots.

### Fixed

- Saying nothing no longer types "Thank you." or other invented words. Sussurro compares the recording with the room's own background noise, and if no voice stands out, Whisper doesn't run at all.
- Starting a new dictation right after "Nothing heard" could keep the single grey dot instead of the moving bars.

## [1.5.3] - 2026-12-16

### Removed

- The round logo no longer stays above the taskbar between dictations. The pill appears only while you talk and write, opening from the logo into the dots as before.

## [1.5.2] - 2026-12-16

### Fixed

- Pointing at the pill showed the busy (loading) cursor; it now shows the hand.

## [1.5.1] - 2026-12-16

### Added

- Click the pill to start talking hands-free; click again to stop. It grows a little when you point at it.
- Right-click the pill: the Sussurro menu, plus Hide for 1 hour and Turn off the pill.

### Changed

- The pill is 10% smaller, its dark glass is slightly see-through, and the logo's white disc is a little smaller so the ring has room to breathe.
- Five smaller dots while you talk, instead of four.
- Nothing heard shows one still grey dot.
- Smoother animation: the pill now draws about 64 times a second instead of about 32.

## [1.5.0] - 2026-12-16

### Added

- The pill is now the round Sussurro logo, sitting above the taskbar. Hold the talk key and it opens: the logo glides left, splits into four dots that bounce with your voice, and "Listening" comes in on the right. When you let go it says Transcribing and the dots calm to a slow wave; when the words go in it folds back into the logo with a small bounce. "Nothing heard" gets a short head-shake; a cancel folds straight back.
- Settings › Dictation › Keep the pill on screen (on by default). The logo hides during full-screen games and videos.

## [1.4.3] - 2026-12-16

### Changed

- The voice bars on Home are all white while you talk; the red tail is gone.

## [1.4.2] - 2026-12-16

### Added

- Pick up where you left off: stop mid-sentence and dictate again within 20 seconds in the same window, and the new part joins the sentence: a space, a small first letter (names and your words keep their capitals), and the full stop from the last part taken back. Works in terminals too. Typing any key, pressing Enter or switching window starts a fresh sentence.

### Changed

- Far fewer "...". A pause in the middle of a sentence no longer turns into an ellipsis; at the end it becomes a full stop that the next dictation can carry on from. Say "dot dot dot" if you want one.

## [1.4.1] - 2026-12-16

### Added

- Experimental: More accurate (Settings › Experimental). Whisper weighs five possible sentences instead of one and keeps the best (beam search). It can help with names, noise and mumbling; each dictation takes a bit longer. Off by default.

### Changed

- New versions show up within about 5 minutes instead of up to 30. The check is a tiny "not modified" reply from GitHub when nothing changed, so it costs almost nothing.

## [1.4.0] - 2026-12-16

### Added

- Other apps' sound is muted while you talk and put back after; only apps that are playing, and apps you muted stay muted. On by default; Settings › Dictation.
- Smart text: Sussurro looks at the text around your cursor and fits the dictation to it. A space when it would stick to the word before, a small first letter in the middle of a sentence (names, acronyms and your dictionary words keep their capitals), and no full stop when the sentence carries on after the cursor. On by default; Settings › Dictation.
- Light or dark, your choice: Settings › Window › Appearance has System, Light and Dark. System follows Windows as before. It changes at once, the tray menu too.
- The window and the tray menu in Portuguese (from Portugal): Settings › Window › Window language. System picks Portuguese when Windows is in Portuguese. The dictation language is a separate setting, now called Dictation language. Release notes stay in English.
- Keyboard shortcuts: Alt+Up and Alt+Down move to the page above or below, Ctrl+[ and Ctrl+] (or Alt+Left and Alt+Right) go back and forward through the pages you opened, Ctrl+F jumps to the History search, Ctrl+1 to Ctrl+6 open a page, and Esc closes a popover.

## [1.3.2] - 2026-12-16

### Changed

- Cleaner sidebar: the "Ready · GPU" pill is gone. Home's big card already shows whether Sussurro is ready, listening or writing, and now also says when something went wrong.

## [1.3.1] - 2026-12-16

### Changed

- New start and stop sounds: soft, low taps (Google's Material Design navigation sounds) instead of the ticks, and quieter. A forward tap when Sussurro starts listening, a back tap when you let go, and a muted tap for cancel.

## [1.3.0] - 2026-12-16

### Added

- Write while I talk: long dictations are written in pieces while you talk, so a minute of speech is ready about as fast as a short sentence when you let go. Sussurro cuts only at pauses, keeps one language for the whole dictation, and still pastes everything at once. Short dictations work exactly as before. On by default, in Settings > Speech engine.
- Start and stop sounds: a soft tick when Sussurro starts listening, a lower one when you let go, and a gentle note when you cancel with Esc. Off by default: switch on "Sounds" in Settings > Dictation, where the play button lets you hear them first.

### Fixed

- Learning from your corrections now works in boxes whose other text keeps changing, like a terminal or a busy chat: Sussurro only compares the words around your dictation.

## [1.2.4] - 2026-12-16

### Fixed

- Clicking a word in History or Home's Recent list now opens the box to fix it. It closed again straight away before, so the click seemed to do nothing.

## [1.2.3] - 2026-12-16

### Fixed

- A new version shows up when you bring the window back to the front, not only when it first opens, so a window left open for hours still finds updates.

## [1.2.2] - 2026-12-16

### Fixed

- On PCs without the Windows 11 see-through backdrop, the dark sidebar is now the same soft grey as everywhere else instead of near-black.

## [1.2.1] - 2026-12-16

### Added

- Fix a word from History: click any word Sussurro got wrong and type the right spelling. The dictation is corrected in place, and the word goes into your Dictionary so Sussurro spells it that way from now on (a misheard word like "Higsfield" is also swapped for "Higgsfield" by itself next time, except everyday words). Drag across two or three words, or Shift+click a neighbour, to fix "git hub" into "GitHub". The notice offers Undo, and "Fix all" when other dictations have the same mistake. Works in Home's Recent list too, and clicking anywhere else on a line still copies it.

### Changed

- Insights redesigned: time saved up top, a calendar of the last six months, where you talk and your speed over time.

## [1.2.0] - 2026-12-16

### Added

- Learn from your corrections: when you fix a word Sussurro got wrong right after dictating (say "Higsfield" to "Higgsfield"), it adds the word to your Dictionary by itself and shows "Learned: Higgsfield". Learned words carry a small "Learned" tag in the Dictionary, and the window offers Undo when it is open.
- "Learn from my corrections" in Settings > Dictation, on by default. Sussurro reads back the text box for a few seconds after a dictation, never password fields or apps running as administrator. Nothing leaves this PC and only the learned words are kept. It pauses while Keep history is off.
- Insights: a new page with your speaking speed, the words the dictionary fixed for you, total words dictated (with what that adds up to, from an email to a novel), which kinds of apps you dictate into, how many apps you've used, and your daily streak on a calendar you can page back through. Hover for the details. Worked out on this PC from your history.
- Hands-free: double-tap the talk key and Sussurro keeps recording without you holding it; tap once more to stop. Long dictations can run up to 10 minutes. Holding the key works exactly as before, and it can be switched off in Settings > Dictation.

## [1.1.1] - 2026-12-16

### Fixed

- The sidebar is readable again in dark mode: Windows could draw a light backdrop behind it, leaving white text on light grey.
- Home shows "Listening" the moment you press the talk key, and its bars follow your voice from the start, even when you are dictating into another app. They now use the same microphone level as the floating pill.

## [1.1.0] - 2026-12-16

### Added

- A welcome for new users: three quick screens to pick your microphone and try a first dictation.
- "What's new" in Settings, next to "Check now": every version's changes, and the newest release with an "Update now" button when one is out.
- Home shows your voice live: the card reads "Listening" and its bars move with your microphone while you talk.
- A new tray menu: rounded, with your last dictation (click to copy), the language and how text is inserted, all in one place.
- Empty History, Dictionary and Snippets pages now say what to do, with a button to start.

### Changed

- The window has its own title bar: the sidebar runs to the top and the minimise, maximise and close buttons sit in the app's colours.
- On Windows 11 the sidebar lets a soft tint of your wallpaper through.
- The open page is marked Windows 11 style, titles and numbers are bolder, and secondary text is easier to read.
- Pages, switches, numbers and hover states move smoothly instead of snapping.

## [1.0.2] - 2026-12-15

### Fixed

- Sussurro now starts on PCs without the Visual C++ runtime or a Vulkan driver. It used to fail with "DLL not found"; it now falls back to the processor.
- Auto language is more reliable: it listens only to your voice (not the silence around it), checks close calls in both languages, and leans toward the language you just used in the same app.
- The talk key no longer gets stuck after locking the PC, Ctrl+Alt+Del or an admin prompt.
- The keyboard listener runs on its own thread, so a slow clipboard can't freeze typing or make Windows drop the talk key.
- The first model download resumes after a dropped connection, retries on its own, and never hangs.
- The previous clipboard is put back only after the app you dictated into has pasted, and never over something you copied meanwhile.
- Pressing the talk key while the last dictation is still being written now records instead of losing your words.
- Short real phrases like "Obrigado." or "Thank you." are no longer thrown away.
- Recordings stop by themselves after 5 minutes.
- "Later" on the update banner now hides it for a day instead of skipping the version for good; "Skip this version" is separate, and "Check now" always shows the newest version.
- Changes made from the tray menu are no longer undone by the window.
- The app icon refreshes in the taskbar and Start menu after an update.
- The sidebar logo is smooth, and the whole page scrolls with one scrollbar on the window's edge.
- Tray "Quit" no longer leaves a ghost icon.
- Narrow windows: Settings controls stack under their text and "Add snippet" stays visible.
- The window uses much less CPU when minimized, and History stays fast with thousands of dictations ("Show more" past 500).
- Keyboard: Ctrl+1 to 5 switch pages, Ctrl+F searches History, Esc cancels, and focus is visible. Faint text is easier to read.
- Click a dictation in History to copy it. Errors stay on screen until you close them.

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

[Unreleased]: https://github.com/DiogoSalvador09/sussurro/compare/v1.6.5...HEAD
[1.6.6]: https://github.com/DiogoSalvador09/sussurro/compare/v1.6.5...v1.6.6
[1.6.5]: https://github.com/DiogoSalvador09/sussurro/compare/v1.6.4...v1.6.5
[1.6.4]: https://github.com/DiogoSalvador09/sussurro/compare/v1.6.3...v1.6.4
[1.6.3]: https://github.com/DiogoSalvador09/sussurro/compare/v1.6.2...v1.6.3
[1.6.2]: https://github.com/DiogoSalvador09/sussurro/compare/v1.6.1...v1.6.2
[1.6.1]: https://github.com/DiogoSalvador09/sussurro/compare/v1.6.0...v1.6.1
[1.6.0]: https://github.com/DiogoSalvador09/sussurro/compare/v1.5.3...v1.6.0
[1.5.3]: https://github.com/DiogoSalvador09/sussurro/compare/v1.5.2...v1.5.3
[1.5.2]: https://github.com/DiogoSalvador09/sussurro/compare/v1.5.1...v1.5.2
[1.5.1]: https://github.com/DiogoSalvador09/sussurro/compare/v1.5.0...v1.5.1
[1.5.0]: https://github.com/DiogoSalvador09/sussurro/compare/v1.4.3...v1.5.0
[1.4.3]: https://github.com/DiogoSalvador09/sussurro/compare/v1.4.2...v1.4.3
[1.4.2]: https://github.com/DiogoSalvador09/sussurro/compare/v1.4.1...v1.4.2
[1.4.1]: https://github.com/DiogoSalvador09/sussurro/compare/v1.4.0...v1.4.1
[1.4.0]: https://github.com/DiogoSalvador09/sussurro/compare/v1.3.2...v1.4.0
[1.3.2]: https://github.com/DiogoSalvador09/sussurro/compare/v1.3.1...v1.3.2
[1.3.1]: https://github.com/DiogoSalvador09/sussurro/compare/v1.3.0...v1.3.1
[1.3.0]: https://github.com/DiogoSalvador09/sussurro/compare/v1.2.4...v1.3.0
[1.2.4]: https://github.com/DiogoSalvador09/sussurro/compare/v1.2.3...v1.2.4
[1.2.3]: https://github.com/DiogoSalvador09/sussurro/compare/v1.2.2...v1.2.3
[1.2.2]: https://github.com/DiogoSalvador09/sussurro/compare/v1.2.1...v1.2.2
[1.2.1]: https://github.com/DiogoSalvador09/sussurro/compare/v1.2.0...v1.2.1
[1.2.0]: https://github.com/DiogoSalvador09/sussurro/compare/v1.1.1...v1.2.0
[1.1.1]: https://github.com/DiogoSalvador09/sussurro/compare/v1.1.0...v1.1.1
[1.1.0]: https://github.com/DiogoSalvador09/sussurro/compare/v1.0.2...v1.1.0
[1.0.2]: https://github.com/DiogoSalvador09/sussurro/compare/v1.0.1...v1.0.2
[1.0.1]: https://github.com/DiogoSalvador09/sussurro/compare/v1.0.0...v1.0.1
[1.0.0]: https://github.com/DiogoSalvador09/sussurro/releases/tag/v1.0.0
