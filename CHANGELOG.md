# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/). Versions follow
the year and month of the release: `26.12` is December 2026, and `26.12.1` the next release of
that month.

## [Unreleased]

### Added

- Use the app in French: it follows the language of the system, or the one chosen in the settings of the app on the desktop, and in those of Android for the app, since version 13. The notifications and the tile of the Quick Settings follow it too, as does the icon in the tray while the library is shared.
- Hold the left button on the video in picture in picture to change the speed, as in the window.
- Hold Shift while resizing the picture in picture to keep the proportions of the video, on Windows, even if Shift is released before the button.
- See in the corner of the video which key was pressed and what it did, when it mutes the sound, changes the speed or hides the UI on the desktop.

### Changed

- Fade the controls of the picture in picture, and the close button of the small player, in and out on the desktop.
- Let the menus extend past the window on Windows and Wayland, so that a small window no longer squeezes them.
- Find "Stop" under the name "Close Media" in the menu of the video and in the keyboard shortcuts, as it closes what is playing.
- Open the picture in picture where it was left and as large, always with the proportions of the video.
- Let the controls hide while the button is held over the video to change the speed on the desktop.
- Open or close the library beside the video with its button in the title bar on the desktop; the name of the folder still shows it in the whole window.

### Removed

- The full screen button of the title bar on the desktop: double-click the video, press F or use the menu instead.

### Fixed

- Open the menu of a field of the settings below it, or above it near the bottom of the screen, rather than beside it or over it on the desktop.
- No longer flash the title of a video over it while it opens on the desktop.
- Change the speed with the keys on Windows with a keyboard that types the brackets with AltGr, such as a French one, and in picture in picture.
- Find the volume again on the desktop even when the app did not quit by itself the last time.
- Double-click the video several times in a row to enter and leave full screen each time on the desktop.
- Let the video grow from its place into full screen, and back, without showing for a moment in the top left corner on Windows.
- Resize the picture in picture from its top edge without changing the speed of the video on Windows.
- Open the window in place when it is maximized, as when leaving picture in picture, without its title bar going past the top of the screen for a moment on Windows.
- Press the title bar, or the video in picture in picture, to move the window without freezing it for a moment on Windows.
- Reach the Picture in Picture button in a small window on the desktop: the buttons of the window no longer cover it.

## [27.01] - 2027-01-01

### Added

- Open videos and music with Visora from Open With in the file manager on Linux, or make it the default player.
- Open videos and music with Visora from Open With in another app on Android, such as a file manager or a mail: a file of the phone plays where you left it, with its series and its subtitles. It replaces the queue.
- Install Visora Nightly beside Visora, with a yellow icon, to try the latest changes from its own Flatpak branch and APK.
- See the title of the media at the top of the player on Android, with its controls, and hold it to copy it.
- Update Visora on Android from the app: it looks for a new release once a day, or a new nightly for Visora Nightly, shows what changed, downloads it in the background on Wi-Fi when the battery is neither low nor saving, going on from where a stopped or cut download left off, and installs it with a tap once downloaded, then tells you it is installed to go back to Visora. Turn the daily check off, or check now, in the general settings.
- Use new shortcuts on the desktop: Ctrl + H for Recent, B for the library beside the video, L for the queue, bookmarks and chapters, A for the audio tracks and S for the subtitle tracks, also shown in the menu of the video.
- Change the volume with ↑ and ↓, skip further with Ctrl + ← and Ctrl + →, change the speed with [ and ], back to normal with =, and hide or show the UI with H, on the desktop.
- Control Visora from the media controls of the Linux desktop and the media keys of the keyboard: see what plays, play, pause, seek, go to the next or previous media, change the volume and the repeat mode (MPRIS).
- Control Visora from the media controls of Windows, beside the volume and on the lock screen, and the media keys of the keyboard: see what plays with its picture, click it to come back to Visora, play, pause, seek, and go to the next or previous media.
- Go back and forward in the library with Alt + ← and Alt + →, or the side buttons of the mouse.
- Go through the library, the panel over the video, its menus, its popups and the settings with the keyboard on the desktop: Tab and Shift + Tab move from one thing to the next, the arrows move in the grid of the library and in a menu, and Enter opens or chooses what is outlined, or the first result of a search in the library.
- Run Visora twice with `--profile`, each profile with its own library, history and settings, named in the title of its window.
- Hold Space, or the button over the video, to play at 2x until you let go, or hold a finger on the video on Android; choose the speed, from 0.25x to 4x, in the settings.
- Set a sleep timer for every playback in the general settings, which pauses it after a while or at the end of the media; choose another one in the player, now also on Android, until Visora quits.
- Share your library with your other devices on the desktop, from Share the Library… in the menu: each device asks once to be let in, over an encrypted connection. On the other device, add its id under Stream in the library, browse and search its folders as your own, with their pictures and how far you played each video, and play its videos where you left them, on any device, with the tracks you chose. Subtitles you add or download for them are kept with the video on the device that shares it. Share without opening the window with `--share`.
- Add a device on Android by scanning the QR code shown in Share the Library… on the desktop.
- Open Share the Library… with Ctrl + Shift + S on the desktop, and close its window with Escape.
- Keep the device that shares its library awake while another one reads it, and for a while after it leaves (5 minutes by default, or longer, or always), the screen free to turn off; on Linux, also with the lid closed, its screen locked, if you choose it in the sharing settings, and lock and turn off the screen from the icon in the tray.
- Watch a film without the black bars written in its picture: Visora finds them and leaves them out, so it fills more of a wide or phone screen without hiding any of the picture. Choose another crop, or none, under Crop in the video options, now also on Android.
- Open the queue, bookmarks and chapters with L over the library too, while the video plays in the small player.
- Keep sharing your library once Visora is closed, from an icon in the tray that opens Visora again or stops sharing; share as soon as Visora starts, stop sharing when quitting, or hide the icon, in the Sharing settings.
- See the icon in the tray on Windows too while your library is shared: point at it to see how many devices are connected, click it to open Visora again, or right-click it to lock and turn off the screen, or stop sharing.
- Start sharing your library without opening Visora, from Visora Server in the applications of the Linux desktop, which shows its icon in the tray.
- Share your library from a machine without a screen with `visora-server`, and let devices in from the command line (`visora-server pending`, `accept`, `forget`).
- See only the buttons that do something in Recent, without the arrows to go back and forward.
- Watch a video upright on Android, under the status bar with its title and the queue below it, each media with a large picture. Scroll them up, or the panel of the tracks and options, to make a tall video smaller and see more of them. Turn the phone, tap the full screen button or slide the video up to watch it over the whole screen, upright for a vertical video; pull the queue down to watch only the video, upright. Slide it down, or up when upright, or tap the button again, to come back; slide it down when upright to minimize it. The button at the top left minimizes the player, and the library stays sideways when it was; a tap on the minimized player brings it back in its box, or over the whole screen sideways if it was minimized from there. The screen turns as the system says, without its own rotation lock in the player.
- Slide the tracks panel away on Android from anywhere on it, down when it is under the video, once its list is at the top, or to the right when it is beside it.
- Read the library of your other devices on Android, under Stream in the drawer: add a device by pasting its id, browse its folders with their pictures and how far you played each video, and play its videos where you left them, with the tracks you chose and the subtitles it keeps.
- Share the library of your phone with your other devices, from Share This Library in the menu of the library: it stays shared once Visora is closed, its notification lets in the devices that ask or stops sharing, and the phone stays awake while a device reads it. Share as soon as Visora starts, or choose how long the phone stays awake with no device, in the Sharing settings.
- Share the library of your phone, or stop sharing it, from a tile of the Quick Settings on Android, without opening Visora: it shows how many devices read the library, and a long press opens the page of sharing.
- Select text in a field on Android by holding a finger on a word, then sliding it; tap twice to select a word, three times for the whole text, also with the mouse on the desktop.
- Move the caret and the ends of the selection in a field on Android with their handles, and cut, copy, paste or select all from the bar above them, shown when you select or tap the caret.
- Right-click a field on the desktop to undo, redo, cut, copy, paste or select all.
- Move or select a word at a time in a field with Ctrl + ← and Ctrl + → (Alt on a Mac), with Shift to select, and delete a word with Ctrl + Backspace and Ctrl + Delete, also with a keyboard plugged into an Android phone.
- Move the caret by sliding on the space bar of the keyboard on Android, and see the text of a long field scroll with it, rather than jump.
- Open the quick settings over the video with , on the desktop, and close them with it, also from the menu of the video.
- Play videos on Windows with hardware decoding through D3D11VA, falling back to the CPU, the pictures staying in the memory of the GPU until they are shown, which leaves the processor little to do.
- Install Visora on Windows with an installer, for the current user only and without an administrator, and open videos and music with it from Open With in the file explorer. Visora Nightly installs beside it.
- Make Visora the default player of Windows from the general settings, which open the right page of Windows, and still tell an MKV video from an MP3 in the file explorer.
- Select several videos or songs in the file manager and open them together with Visora: they play in order, as the queue.
- Show the folder open in the library in the file explorer, with a right click beside its files, as for a file.
- Open a folder with Visora from its menu in the Windows file explorer, if you tick it in the installer.
- Install Visora on a Windows machine with an ARM processor with an installer of its own.
- Play, pause, and go to the next or previous media from the preview of Visora in the Windows taskbar.
- Open one of the last three videos you played with a right click on the icon of Visora in the Windows taskbar or start menu. Remove one there to forget it in Visora too.
- Start sharing your library without opening Visora on Windows, from Visora Server in the start menu.
- Find what Visora and its sharing server logged in the `logs` folder of their cache, to tell of a problem: at most 4 MB in all, and nothing leaves your machine.
- Update Visora on Windows from the app: an Update button in the title bar tells of a new release, or of a new nightly for Visora Nightly, looked for once a day. See what changed, download it, then install it: Visora closes, and opens again once updated. Turn the daily check off, or check now, in the general settings.
- Play the videos of your other devices one after the other: the series of the one you play comes in your queue, where you can also add others, beside those of this device, from their menu. Those of a device that is off are skipped.
- Find the videos played from your other devices in Recent, and in the history on Android, with their pictures and how far you played them.
- Remove a media from the queue with a right click on it on the desktop, or by holding a finger on it on Android, except the one that plays, or clear the queue around it from the same menu.
- Open the devices you added from the home page of Visora on Android, under Stream.
- See the time left instead of the position on the desktop with a click on one of the times beside the timeline, as on Android, and go back to it with another click.

### Changed

- Read what an update changes in a wider popup, with a scroll bar, and a button that goes straight to its end.
- Play up to 4x, rather than 2x.
- Find fewer settings: the screen always stays on while a video plays, a double click always goes to full screen, playback always starts at normal speed, the grid or list of the library is only chosen in the library itself, and the subtitles on the timeline in the quick settings of the player.
- Remove all recents from the menu of Recent on the desktop, or of the history on Android, in place of the Privacy settings: Visora now always remembers where you stopped.
- See the whole library beside the queue, bookmarks and chapters on the desktop, which no longer cover its last columns while the small player is shown.
- See the whole picture of a video taller than wide in the library and in the queue on Android, instead of its middle.
- See popups fade away when they close, and the version or the id of the device fade into "Copied" and back when you copy it.
- See menus on Android rise into place when they open and fade away when they close.
- Change the speed, zoom, repeat, delays and statistics on Android from the gear over the video: a Playback tab beside Audio and Subtitles in the panel of the tracks.
- Play a media of the queue with a single click.
- Find a subtitle file you added by hand with the video next time: it is copied to the `Subs` folder beside it, in a folder named like the episode for a series, as subtitles downloaded from OpenSubtitles now are. Where that folder cannot be written, as often on Android, both are kept in a folder of the app for that video, read with it every time.
- Recognize Visora by its logo in the Android notification and status bar.
- Read larger subtitles on Android with the phone upright, just under the video rather than at the bottom of the screen.
- Play videos on Android with less work for the phone: the screen shows the decoder's pictures itself, as other video players do.
- Go back and forward within the Library or Recent on the desktop: choosing one of them starts a new history, as on Android.
- Add a folder from the menu of the library on the desktop, with a right click, rather than from the sidebar.
- Press Escape in a text field to leave it with its text kept, rather than clearing it: press it again to close the popup, or what else is open.
- Close the library beside the video, or the queue, with Escape, as the panel over the video.
- Change the speed without the video stopping for a moment, from the panel or by holding Space.
- Play or pause with Space when you let go of it, rather than when you press it, now that holding it changes the speed; the same for a click on the video.
- See the video glide into the small player card on the desktop, and out of it back to its place, the card fading in, with the library drawn whole while it grows or shrinks.
- See buttons, rows and the cards of the library fade into their color when hovered, clicked or touched, and back out of it, even after a quick tap; turned off with the animations.
- Tell Visora Nightly from Visora in the Windows taskbar by its yellow icon.
- See a single title bar on Windows, that of Visora, with the title and the buttons of the window, rather than that of Windows above it.
- Reach the buttons of the window on the desktop from its very corner: they are larger, as high as the title bar, and go up to the edge.
- Show the library in the whole window from its button at the top left on the desktop, rather than beside the video, which B still does.
- Read tooltips on the desktop without the cursor over them, and those of the title bar below it.
- Find what the mouse does, the speed of a held Space, the skip amounts and when the controls hide in the Player settings on the desktop, and only the keyboard shortcuts in Controls.

### Fixed

- Open Visora on Android without a flash of gray, then black: the launch screen has the color of the app, and stays until the library is drawn.
- Refresh the external tracks to see those whose file was deleted go away, rather than stay in the list, and no longer marked as downloaded among the subtitles found online.
- Watch a video in full screen on the desktop without the bottom bar after pressing F: it now hides with the cursor.
- Tap a list on Android as soon as it is scrolled to its end, such as a subtitle found online: the tap is no longer lost while the list seems to be still.
- Start with an empty queue after closing the player, rather than find what was in it before under the next video.
- Keep your place in the tracks on Android when a subtitle download ends, rather than seeing the list move down by a row.
- Watch the video on Android without it shaking for a moment after the tracks panel closes or opens, while the controls are hidden.
- See the whole screen on Android after minimizing a video quickly turns the screen, rather than only its top, the rest staying black.
- Keep what you played and chose when Visora and its sharing server start together, rather than one of them sometimes writing over what the other just saved.
- See where you type in a field: the caret blinks, no longer covers the first letter of the hint in an empty field, and gives way to the selection.
- Close the panel of the tracks and options with a click on any button around the video on the desktop, or on the library, the queue or the title bar, as with one on the video.
- Open a folder or a disk of the library itself in the file manager on the desktop, rather than the folder that contains it, and the closest folder when the file to show is missing, such as the configuration file before any setting is changed.

## [26.12.1] - 2026-12-25

### Added

- Install Visora on Android from each release, with a signed APK for the processor of the phone.

### Changed

- Press F on the small player card to watch its video in full screen, and leave the full screen to get the card back.
- See the video glide from where it was when the window enters or leaves the full screen.
- Press Q to make the player a small card above the library, and again to bring it back.
- Tap larger buttons, rows and text on Android.
- Browse the settings on Android one section at a time, choose the subtitle font, languages and style, the preferred audio language and the animations, reset each section, and read about the app.
- Open About from the bottom of the settings sidebar, click the version to copy it, and follow the links to the license, the source code and the issues.
- Add back the folders the library started with, such as Download on Android, and add a folder from the library settings.
- Find the media played lately as cards on the home page on Android, above the folders of the library.
- See the path of a folder on Android, tap one of the folders that lead to it to go there, and go back to the folder seen before.
- Hold a media or a folder on Android to add it to the queue, remove it from the recent ones, or select others with it, and hold a folder to add it to the library or remove it.
- Open the drawer on Android with the menu button or by sliding toward the right, and go to the home page, the library or the whole history, as lists.

### Fixed

- Show the system bars when the settings are opened from the full-screen player on Android.
- Get the window back as it was, maximized or in full screen, when leaving the picture in picture.
- Read the subtitles in the picture in picture and on the small player card.
- Play 10-bit videos on the GPU on more Android phones, such as those with an Adreno 630, without copying their pictures.
- See the buttons, rows and cards light up under the finger on Android.
- Leave the app with the back button on Android, still hearing what plays.
- Tap the notification to get the player back over the whole screen on Android.

## [26.12] - 2026-12-22

First release, as a Flatpak for x86_64 and aarch64 Linux.

### Added

- Play videos with hardware decoding through VAAPI, falling back to the CPU.
- Change the speed without changing the pitch, and play in reverse.
- Show subtitles from the media or from separate files, in any text encoding.
- Search and download subtitles on OpenSubtitles, with an optional account.
- Set the delay, size and style of subtitles.
- Choose the audio track, its delay and stereo mode.
- Shape the sound with a 10-band equalizer and its presets, night mode and a volume up to 200 %.
- Rotate, zoom, crop and change the aspect ratio of the picture.
- Adjust the brightness, contrast, saturation and hue of the picture.
- Browse video folders in a library with thumbnails, as a grid or a list.
- Resume a media where it was stopped, from the videos played lately.
- Queue the next episodes of a series on their own, and add bookmarks.
- Jump between the chapters of a media.
- Play the video in a small window above the others.
- Stop playback with a sleep timer.
- Show an audio visualizer and playback statistics over the video.
- Play the original audio by default, with subtitles in the system language when it differs.
- Keep a single window open: media opened from elsewhere play in it.

[Unreleased]: https://github.com/VisoraLab/Visora/compare/v27.01...HEAD
[27.01]: https://github.com/VisoraLab/Visora/compare/v26.12.1...v27.01
[26.12.1]: https://github.com/VisoraLab/Visora/compare/v26.12...v26.12.1
[26.12]: https://github.com/VisoraLab/Visora/releases/tag/v26.12
