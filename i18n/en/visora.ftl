# The texts of Visora, in English: the others fall back on them.
#
# `{ $name }` is replaced by what the app gives. A text that counts has one form for each
# plural of the language: see https://projectfluent.org/fluent/guide/selectors.html

## Common

off = Off
all = All
one = One
disabled = Disabled
default = Default
custom = Custom
horizontal = Horizontal
vertical = Vertical
app-description = Play video and audio files
about = About
about-app = About { $name }
version = Version
license = License
source-code = Source Code
report-issue = Report an Issue
application = Application
project = Project
open = Open
add = Add
remove = Remove
reset = Reset
paste = Paste
scan = Scan
stop = Stop
search = Search
confirm = Confirm
refresh = Refresh
cancelled = Cancelled
back = Back
close = Close
minimize = Minimize
maximize = Maximize
menu = Menu
quit = Quit
settings = Settings
more-settings = More Settings
quick-settings = Quick Settings
copied = Copied
switch-on = ON
switch-off = OFF
reset-to-default = Reset to Default
click-to-confirm = Click Again to Confirm
tap-to-confirm = Tap Again to Confirm
playback = Playback
video = Video
audio = Audio
subtitles = Subtitles
subtitle = Subtitle
library = Library
sharing = Sharing
speed = Speed
volume = Volume
position = Position
nothing = Nothing
tracks = Tracks
appearance = Appearance
colors = Colors
output = Output
window = Window
start = Start
order = Order
repeat = Repeat
statistics = Statistics
defaults = Defaults
synchronization = Synchronization
updates = Updates
folders = Folders
motion = Motion
sleep = Sleep
equalizer = Equalizer
sleep-timer = Sleep Timer
sleep-timer-left = { $time } left
sleep-timer-end-of-media = End of Media
minutes = { $count ->
    [one] { $count } Minute
   *[other] { $count } Minutes
}
seconds = { $count ->
    [one] { $count } Second
   *[other] { $count } Seconds
}
one-hour = 1 Hour
# A short time, in a narrow place.
time-minutes = { $minutes }m
time-hours = { $hours }h { $minutes }m

## Keys of the keyboard

key-space = Space
key-hold-space = Hold Space
key-home = Home
key-enter = Enter
key-tab = Tab
key-escape = Esc
key-shift = Shift

## Names of the languages

# This one, as those who speak it call it: how the settings offer it.
this-language = English
language-ar = Arabic
language-zh = Chinese
language-cs = Czech
language-da = Danish
language-nl = Dutch
language-en = English
language-fi = Finnish
language-fr = French
language-de = German
language-el = Greek
language-he = Hebrew
language-hi = Hindi
language-hu = Hungarian
language-id = Indonesian
language-it = Italian
language-ja = Japanese
language-ko = Korean
language-no = Norwegian
language-pl = Polish
language-pt = Portuguese
language-ro = Romanian
language-ru = Russian
language-es = Spanish
language-sv = Swedish
language-th = Thai
language-tr = Turkish
language-uk = Ukrainian
language-vi = Vietnamese
language-unknown = Unknown Language
language-any = Any
# The language a media was made in.
language-original = Original
language-system = System
language-system-named = System ({ $languages })

## Playing

play = Play
pause = Pause
previous = Previous
next = Next
play-key = Play (Space)
pause-key = Pause (Space)
fullscreen = Fullscreen
fullscreen-key = Fullscreen (F)
exit-fullscreen-key = Exit Fullscreen (F)
pip = Picture in Picture
pip-key = Picture in Picture (I)
pip-leave = Back to the Window (Esc)
from-the-beginning = From the Beginning
forward = Forward { $time }
backward = Back { $time }
repeat-off = Repeat Off
repeat-all = Repeat All
repeat-one = Repeat One
mute = Mute
audio-tracks = Audio Tracks
subtitle-tracks = Subtitle Tracks
add-subtitles = Add Subtitles…
close-media = Close Media
previous-item = Previous Item
next-item = Next Item
show-ui = Show UI
hide-ui = Hide UI
lists = Lists
show-statistics = Show Statistics
open-media = Open Media
open-files-menu = Open File(s)…
open-folder-menu = Open Folder…
open-dialog-failed = Cannot show the file dialog
drop-file = Drop a file here, or press Ctrl+O
move-to-trash = Move to Trash
opening = Opening…
cannot-play = Cannot play
cannot-open-media = Cannot open the media: { $error }
cannot-open-file = Cannot open this file: { $error }
# Why the screen stays on, for the system.
playing-video = Playing a video
notice-muted = Muted
notice-volume = Volume { $percent } %
notice-ui-hidden = UI Hidden
notice-ui-shown = UI Shown

## Lists beside the video

queue = Queue
bookmarks = Bookmarks
chapters = Chapters
chapter = Chapter { $number }
no-chapters = No chapters
bookmark-count = { $count ->
    [one] { $count } Bookmark
   *[other] { $count } Bookmarks
}
remove-from-queue = Remove from Queue
clear-queue = Clear the Queue

## Options of the media

subtitle-timeline = Show Subtitle Timeline on Seekbar
reverse = Reverse
audio-visualizer = Audio Visualizer
visualizer-spectrum = Spectrum
visualizer-waveform = Waveform
audio-language = Audio Language
subtitle-language = Subtitle Language
stereo-mode = Stereo Mode
speakers = Speakers
speakers-stereo = Stereo
speakers-mono = Mono
speakers-swapped = Reverse Stereo
speakers-left = Left
speakers-right = Right
audio-track-delay = Audio Track Delay
audio-delay = Audio delay
subtitle-delay = Subtitle delay
subtitle-track-delay = Subtitle Track Delay
subtitle-speed = Subtitle Speed
subtitle-duration = Subtitle Duration Factor
subtitle-font = Subtitle Font
subtitle-offset = Subtitle Offset
font = Font
font-size = Font Size
text-color = Text Color
outline-color = Outline Color
outline-thickness = Outline Thickness
background-opacity = Background Opacity
size-smallest = Smallest
size-smaller = Smaller
size-small = Small
size-auto = Auto
size-large = Large
size-larger = Larger
outline-none = None
outline-thin = Thin
outline-normal = Normal
outline-thick = Thick
framing = Framing
flip = Flip
flip-none = None
rotate = Rotate
zoom = Zoom
zoom-about = How large the picture is drawn in the space there is
zoom-fit = Fit
zoom-fit-about = The whole picture, as large as it fits: bars may be left around it
zoom-fill = Fill
zoom-fill-about = No bars around the picture: some of its edges are hidden instead
zoom-quarter = 1:4 Quarter
zoom-half = 1:2 Half
zoom-original = 1:1 Original
zoom-double = 2:1 Double
aspect-ratio = Aspect Ratio
aspect-ratio-about = Forces the shape of the whole picture, for a video that looks squeezed or stretched
crop = Crop
crop-about = Leaves out a part of the picture, which then fills more of the screen
crop-bars = Black Bars
crop-bars-about = Leaves out the black bars written in the picture of the video
crop-none = None
crop-none-about = Shows the whole picture, black bars included
brightness = Brightness
contrast = Contrast
saturation = Saturation
hue = Hue
color-white = White
color-light-gray = Light Gray
color-dark-gray = Dark Gray
color-yellow = Yellow
color-green = Green
color-cyan = Cyan
color-orange = Orange
color-black = Black
open-video-settings = Open Video Settings
open-audio-settings = Open Audio Settings
open-subtitle-settings = Open Subtitle Settings
open-advanced-settings = Open Advanced Settings

## Statistics over the video

stats-frame-rate = Frame Rate
stats-shown = Shown
stats-dropped = Dropped
stats-bitrate = Bitrate
stats-buffered = Buffered
stats-speed-backward = { $speed }, backward

## Tracks

# No track of this kind.
track-none = None
embedded-tracks = Embedded Tracks
external-tracks = External Tracks
online-tracks = Online Tracks
no-sound-output = No sound output is available
refresh-files = Refresh Files
add-file = Add File
track-number = Track { $number }
track-unsupported = { $name } (not supported yet)
cannot-send-file = Cannot send { $file }
cannot-read-file = Cannot read { $file }: { $error }
subtitles-too-big = { $file } is too big to be subtitles
cannot-keep-subtitles = Cannot keep the subtitles on { $device }: { $error }
cannot-write-subtitles = Cannot write the subtitles: { $error }

## Subtitles found on OpenSubtitles

online-none-found = No subtitles found
online-source = From OpenSubtitles.com
online-source-left = From OpenSubtitles.com, { $count ->
    [one] { $count } download
   *[other] { $count } downloads
} left today
online-change = Change the Search Options
online-signed-in = Signed In to OpenSubtitles as { $user }
online-sign-in = Sign In to OpenSubtitles: { $limits }
online-search = Search OpenSubtitles.com
online-searching = Searching OpenSubtitles.com…
online-no-title = No title
online-hash = Hash
online-hash-match = Hash Match
online-downloading = Downloading…
online-downloaded = Downloaded
online-downloads = { $count ->
    [one] { $count } download
   *[other] { $count } downloads
}
online-hearing-impaired = Hearing Impaired
online-machine-translated = Machine Translated
online-limits = 5 downloads a day without an account, 20 with a free one
online-sign-in-again = Sign in to OpenSubtitles again, in the settings
online-no-key = This build has no OpenSubtitles API key: set { $variable }
online-unreachable = Cannot reach OpenSubtitles: { $error }
online-quota = Cannot download more subtitles today
online-account-required = Cannot download subtitles without an OpenSubtitles account
online-wrong-credentials = Cannot sign in to OpenSubtitles: wrong username or password
online-session-expired = Cannot use the OpenSubtitles session anymore
online-too-fast = Cannot ask OpenSubtitles that often
online-refused = Cannot use OpenSubtitles: { $error }
online-with-limits = { $error } ({ $limits })
request-title = OpenSubtitles Search
request-name = Title
request-season = Season
request-episode = Episode
request-languages = Languages
request-by-hash = Search by File Hash
account-title = OpenSubtitles Account
account-username = Username, not the email
account-password = Password
account-missing = Type your username and your password
account-not-email = Type your username: OpenSubtitles does not take the email here
account-signing-in = Signing In…
account-sign-in = Sign In
account-sign-out = Sign Out
account-find-username = Find Your Username on OpenSubtitles.com
account-create = Create an Account on OpenSubtitles.com
account-not-kept = The keychain of the system cannot keep the password: sign in again next time
# The name of the user follows.
account-signed-in-as = Signed in as
account-left-of = { $left } of { $all } downloads left today
account-left = { $left ->
    [one] { $left } download left today
   *[other] { $left } downloads left today
}
account-per-day = { $all } downloads a day
account-counted = Downloads count on this account
account-vip = { $quota }, VIP account

## Library

home = Home
history = History
recent = Recent
stream = Stream
item-count = { $count ->
    [one] { $count } item
   *[other] { $count } items
}
selected-count = { $selected } of { $count } selected
play-next = Play Next
add-to-queue = Add to Queue
select-more = Select More
remove-from-recent = Remove from Recent
remove-all-recents = Remove All Recents
remove-all-recents-about = Forgets where you stopped, what you watched and what you chose for each video
show-in-explorer = Show in File Explorer
remove-from-library = Remove from Library
add-to-library = Add to Library
add-folder-to-library = Add Folder to Library
add-folder-to-library-menu = Add Folder to Library…
mark-as-unwatched = Mark as Unwatched
mark-as-watched = Mark as Watched
parent-folder = Parent Folder
sort-name = Name
sort-latest = Latest
sort-largest = Largest
sort-reverse = Reverse Order
expand-key = Expand (Q)
library-beside-key = Library Beside the Video (B)
library-key = Library (Q)
nothing-found = Nothing found
library-empty = Add a folder to see it here
recent-empty = Nothing played yet
folder-empty = Nothing to play here
devices-empty = Add a device to read the library it shares
library-empty-phone = Add a folder to the library with the menu in the top right corner.
devices-empty-phone = Add a device with the menu in the top right corner to read the library it shares.
folder-name-refused = Cannot add a folder with such a name
folder-not-in-storage = Only a folder of the phone's storage can be added.
cannot-read-folder = Cannot read the folder: { $error }
cannot-read-device = Cannot read the library of the device: { $error }
media-permission = Visora needs to read your videos and music to show the folders.
allow-access = Allow access

## Library shared with other devices

add-device = Add a Device
add-device-menu = Add a Device…
remove-device = Remove Device
device-id = Id of the device
device-id-invalid = This is not the id of a device
device-id-about = On the other device, choose Share the Library… in the menu, start sharing, then copy its id here, or scan its code. Its user lets this device in once.
share-this-library = Share This Library
share-this-library-menu = Share This Library…
share-the-library = Share the Library
share-the-library-menu = Share the Library…
device-connecting = Connecting…
device-waiting = Waiting for { $device } to let this device in…
device-connected = Connected · { $id }
server-not-started = The server did not start
# The title of the window.
sharing-window = Sharing - { $name }
sharing-about = Share the folders of your library with your other devices. The connection is encrypted, and only the devices you let in can read them.
sharing-about-phone = Share the folders of the library of this phone with your other devices, even once the app is closed. The connection is encrypted, and only the devices you let in can read them.
sharing-start = Start Sharing
sharing-starting = Starting…
sharing-stop = Stop Sharing
this-device = This Device
this-device-about = On another device, open Stream in the library and add this id, or scan this code with the phone.
this-device-about-phone = On another device, open Stream in the library and add this id, or scan this code with another phone.
tap-to-copy-id = Tap the id to copy it.
devices-asking = Asking to Connect
device-refuse = Refuse
device-accept = Accept
device-forget = Forget
device-forget-about = Forget: it will have to ask again
devices-let-in = Devices Let In
devices-let-in-none = None yet. A device asks the first time it connects.
devices-let-in-about = A device forgotten has to ask again.

## Icon of the server in the tray

tray-open = Open { $name }
tray-lock = Lock and Turn Off the Screen
tray-unread = Shared, no device connected
tray-read = { $count ->
    [one] Shared with { $count } device
   *[other] Shared with { $count } devices
}

## Updates of the app

update = Update
update-whats-new = See What's New
update-checking = Checking…
update-up-to-date = Up to Date
update-failed = Failed
update-available = Available
update-downloading = Downloading { $percent } %
update-downloading-popup = Downloading… { $percent } %
update-ready = Ready to Install
update-installing = Installing…
update-none = No update for now.
update-version = Version { $version } is available.
update-nightly = A newer nightly is available, { $version }. Built from the latest changes, it may break.
update-notes = What's New
update-notes-nightly = Changes Since the Last Release
update-later = Later
update-in-background = In Background
update-install = Install
update-download = Download
update-try-again = Try Again
update-banner-installing = Installing { $name } { $version }…
update-banner-ready = { $name } { $version } is ready to install.
update-banner-failed = { $name } { $version } could not be installed.
update-banner-available = { $name } { $version } is available.
update-not-allowed = Allow Visora to install apps in the settings of the system.
cannot-install-update = Cannot install the update: { $error }
cannot-ask-install = Cannot ask to install the update: { $error }

## Text fields

undo = Undo
redo = Redo
cut = Cut
copy = Copy
select-all = Select All

## Presets of the equalizer

preset-flat = Flat
preset-classical = Classical
preset-club = Club
preset-dance = Dance
preset-full-bass = Full Bass
preset-full-bass-and-treble = Full Bass & Treble
preset-full-treble = Full Treble
preset-headphones = Headphones
preset-large-hall = Large Hall
preset-live = Live
preset-party = Party
preset-pop = Pop
preset-reggae = Reggae
preset-rock = Rock
preset-ska = Ska
preset-soft = Soft
preset-soft-rock = Soft Rock
preset-techno = Techno

## Pages of the settings

pages-app = App
pages-media = Media
pages-system = System
page-general = General
page-interface = Interface
page-player = Player
page-controls = Controls
search-results = Search Results
no-such-setting = No setting has such a name

## Settings

interface-language = Language
interface-language-of-app = Language of the App
sleep-timer-about = Pauses that long after playback starts. The player can choose another one
files = Files
configuration-file = Configuration File
show-in-folder = Show in Folder
reset-all-settings = Reset All Settings
reset-all-settings-about = The library, the queue and the bookmarks stay as they are
choose-in-windows = Choose in Windows…
default-player = Default Player
default-player-about = Opens the settings of Windows, for each type of file
default-player-group = Files Opened with Visora
check-now = Check Now
check-for-updates = Check for Updates
check-automatically = Check Automatically
check-automatically-about = Once a day, in the releases on GitHub
remember-window = Remember Size and Position
start-in-fullscreen = Start Videos in Full Screen
animations = Animations
animations-about = Menus, panels and pages move and fade
resume = Continue Where You Left Off
play-next-automatically = Play the Next Media Automatically
mouse = Mouse
click-to-play = Click to Play or Pause
scroll-wheel = Scroll Wheel
reverse-scroll = Reverse Scroll Direction
hold-speed = Hold to Change the Speed
hold-speed-about = While Space, or the button over the video, is held
hold-speed-about-phone = The speed while a finger is held on the video
skip-amounts = Skip Amounts
short-skip = Short Skip
short-skip-about = Left and right keys
long-skip = Long Skip
long-skip-about = Up and down keys
playback-controls = Playback Controls
hide-after = Hide After
hide-after-about = The mouse, and the bar in full screen, without a move
reset-colors = Reset Colors
hardware-decoding = Hardware Decoding
hardware-decoding-about = Uses the graphics card when it can, from the next media
hardware-decoding-about-phone = Uses the graphics chip when it can, from the next media
enable-equalizer = Enable Equalizer
preset = Preset
bands-and-preamp = Bands and Preamp
preamp = Preamp
maximum-volume = Maximum Volume
maximum-volume-about = Above 100 %, the sound is louder than in the media
volume-step = Volume Step
volume-step-about = For each notch of the mouse wheel
remember-volume = Remember the Volume
night-mode = Night Mode
night-mode-about = Loud sounds are quieter, and voices louder
preferred-audio-language = Preferred Audio Language
visualization = Visualization
show-subtitles = Show Subtitles
show-subtitles-about = As soon as a media that has some is opened
load-subtitle-files = Load Subtitle Files
load-subtitle-files-about = Those beside the video, with the same name
preferred-subtitle-language = Preferred Subtitle Language
vertical-offset = Vertical Offset
vertical-offset-about = Above their usual place, or below if negative
search-languages = Search Languages
search-languages-about = Any language if none is chosen
account = Account
not-signed-in = Not signed in
sign-in-menu = Sign In…
sign-out-menu = Sign Out…
share-at-start = Share When the App Starts
share-at-start-about = With the devices you let in
stop-sharing-at-quit = Stop Sharing When Quitting
stop-sharing-at-quit-about = Otherwise, the library stays shared once the app is closed
tray-icon = Icon in the Tray While Sharing
tray-icon-about = To open the app again or stop sharing. From the next start of sharing
stay-awake = Stay Awake With No Device
stay-awake-about = After the last one leaves, or since sharing started. The screen may turn off
stay-awake-no = No
stay-awake-always = Always
stay-awake-lid = Stay Awake With the Lid Closed
stay-awake-lid-about = While the machine stays awake for the devices. The screen locks and turns off
add-a-folder = Add a Folder
add-a-folder-button = Add a Folder…
add-a-folder-about = The files themselves are never touched
add-button = Add…
no-folder = No folder yet.
removed-folders = Removed Folders
removed = Removed

## Shortcuts, as the settings list them

shortcuts = Keyboard Shortcuts
shortcut-play = Play or Pause
shortcut-speed = Change the Speed
shortcut-skip = Back or Forward { $seconds } s
shortcut-louder = Louder
shortcut-softer = Softer
shortcut-faster = Faster
shortcut-slower = Slower
shortcut-normal-speed = Normal Speed
shortcut-fullscreen = Full Screen
shortcut-minimize-player = Minimize or Maximize the Player
shortcut-ui = Hide or Show UI
shortcut-library = Library Beside the Video
shortcut-library-back = Back in the Library
shortcut-library-forward = Forward in the Library
shortcut-move = Move Through the Library, the Panel or the Settings
shortcut-choose = Open or Choose
shortcut-open-files = Open Files
shortcut-open-folder = Open Folder
