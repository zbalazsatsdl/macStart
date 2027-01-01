# MacStart

A Windows 11 style taskbar for macOS 27, written in Rust, with the glass and the magnification of the Dock. It replaces the Dock with one bar **per monitor**, and each bar shows the apps that have a window **on that monitor**. The windows of an app share one button, or each gets one with its title.

## Build and run

Needs Rust 1.88 or later and the Xcode command line tools.

```sh
scripts/bundle.sh          # builds dist/MacStart.app
open dist/MacStart.app     # move it to /Applications first to start it at login
```

To quit, right-click an empty part of the bar.

On the first run MacStart copies the pinned apps from your Dock and asks for Accessibility access.

MacStart asks for Screen Recording the first time you use a feature that needs it. macOS wants the app to be opened again after that.

While Accessibility is missing, a warning sign shows in the bar. Click it to open the right page of System Settings, or right-click it to hide it for good.

| Permission | Needed for | Without it |
|---|---|---|
| Accessibility | raising, minimizing and closing single windows; window titles; telling which windows are minimized; badges; counting tabs; keeping zoomed windows above the bar; opening Spotlight; moving windows to other monitors; window jars; window pairs; going back to earlier layouts; showing the numbers while the modifiers of the number keys are held | clicks act on whole apps, and which apps are minimized is a guess; the number keys work, but no numbers show |
| Automation of Finder (optional) | emptying the Trash | empty it in Finder |
| Folders such as Downloads (optional) | listing what is new in them | they still open in Finder |
| Screen Recording (optional) | live previews in the flyout; telling when a window is done; pinning pieces of windows | a list of windows |

macOS ties Accessibility to the code signature. `scripts/bundle.sh` signs with the first code signing certificate in your keychain, so the permission survives a rebuild. Without a certificate it signs ad hoc, and you have to grant the permission again after every build.

## What it does

| Action | Result |
|---|---|
| Click the MacStart button, the one with the Apple logo | opens Spotlight, by pressing its keyboard shortcut |
| Click an app with one window here | raises it, or minimizes it if it is already in front |
| Click an app with several windows here | shows them to choose from |
| Click the labeled button of a window | raises it, or minimizes it if it is already in front; a minimized one is restored |
| Click a minimized app, after the separator | restores its window, or shows them to choose from if there are several |
| Click an app while its window is paired with the one in front | goes to that window |
| Drag an app onto another app | pairs their windows, on any monitor |
| Click an app with no window here | opens it, or brings it forward if it is running |
| Point at an app | magnifies it, like the Dock, and shows its windows; each can be closed from there |
| Click a folder | lists the 20 things that were added to it last |
| Click the Trash | opens it in Finder; right-click to empty it |
| Drop files on a folder or the Trash | moves them there; onto another volume they are copied, as in Finder |
| Drag an app along the bar | changes its place, whether it is pinned or not; several buttons of one app move together |
| Drag an app to another monitor | moves its windows there, unless you let go on an app; a labeled button takes only its own window |
| Throw an app at another monitor | the same, without going all the way |
| Click a jar | brings its windows back to where they were, or puts them away again |
| Drag an app onto a jar | puts its windows from this monitor in the jar |
| Scroll over an empty part of the bar | goes back to earlier window layouts |
| Click a pinned piece of a window | shows that window |
| Right-click an app, or a window above it | everything below for its windows, and pin or unpin, hide, close, quit |
| Right-click an empty part of the bar, or the MacStart button | put windows in a jar, swap monitors, quit unused apps, add folders, show the Trash, MacStart settings, quit |
| Click the right end of the bar | shows the desktop |
| Hold ⌃⌥ | numbers the apps on the bar you are working on |
| ⌃⌥ with 1 to 9, or 0 for the tenth | like a click on that button; goes through several windows one by one |

- The bar has the rounded corners of the Dock, but spans the whole monitor. A colored line marks the active app.
- Minimized windows have their own icons after a separator, one for each app. They are smaller and paler, with a white minus sign on an orange disc. A pinned app keeps its usual place as well.
- A window that spans monitors belongs to the one showing most of it. Windows in other Spaces and minimized windows count too.
- An app that runs without any window (often Finder) has no monitor, so it appears on the primary one.
- An icon bounces while its app is starting.
- Pinned apps, folders and the Trash appear on every bar. This can be limited to the primary monitor. The MacStart button is always on every bar.
- Pinned apps come first, then the others in the order in which they were started, until you drag them into another order. The order is the same on all monitors, and an app that was quit comes back to its place.
- **Always show** in the settings pins System Settings or Photos. Their icons have a fixed place just left of the folders and the Trash, also while the apps run. The box is also checked if you pinned the app yourself, and unchecking it unpins the app.
- The first folders are those in the Dock, or Downloads if there are none. Right-click one to remove it or to add another.
- The bar does not cover full-screen apps.

### Labels

Set **Combine windows** to **Never** to give every window a button of its own with its title next to the icon, or to **When full** to do so on each bar that has room for it. Bars without that room show combined icons instead.

- The buttons of one app stay together where its single button would be, oldest window first. Minimized windows keep their own section.
- Labeled buttons share the room, each up to 110 pt for its text, and shrink together. With **Never** they end up as plain icons before any button is left out.
- A bar that shows labels does not magnify.
- Badges, the glow of busy apps, cobwebs and the bouncing of starting apps show only on the first button of their app. The eye and the check mark go on the button of their window.
- Apps without a window on the monitor, folders, the Trash and jars stay icons.

### Counts

A gray number at the lower left of an icon says how many tabs and windows the app has on this monitor, from two up. A window with tabs counts once for each tab, any other window once. With labels, each window has its own number. The red badges at the upper right are those of the Dock, such as unread messages.

- Tabs are counted in Chrome, and in other apps that tell Accessibility about them in the same way, as Safari, Finder and Terminal should. Those of the app in front are counted again about every 10 seconds, others once a minute, and all of them when the pointer comes to the bar.
- Nextpad++ does not mark its tabs as such, so it is on a list in `platform/tabs.rs`.
- Many Electron apps, such as Tabby, and some others, such as Double Commander, do not tell. Only their windows count.

### Number keys

Like Win+1 to Win+9. Hold ⌃⌥ for a moment, and small numbers appear on the apps of one bar: the one on the monitor of the focused window, or else the one with the pointer. Press a digit with ⌃⌥ to act on that button. You need not wait for the numbers.

- Apps are numbered in the order of their buttons, up to ten, with 0 for the tenth. Minimized ones count, and with labels each window has its own number. The MacStart button, jars, folders and the Trash have none.
- The digit opens an app without a window, raises a single window, or minimizes it if it is in front.
- With several windows behind one button, the first press raises the one that was in front last, and each further press goes on to the next.
- The keys are those of the digit row, on every keyboard layout. While MacStart has them, the app in front does not get them. If another app already has one, that number does nothing and is not shown.
- **Number keys** in the settings changes ⌃⌥ to ⌥ or ⌥⌘, or turns them off. With ⌥ alone you can no longer type the characters that it makes from digits. Some versions of macOS refuse shortcuts with ⌥ alone; then no numbers show.
- While VoiceOver is on, ⌃⌥ belongs to it, and MacStart leaves those keys alone.

### Moving windows between monitors

Drag an app's icon out of the bar and let go anywhere on another monitor. Its windows from this monitor move there and keep their place. **Swap Windows Between Monitors** trades everything that is visible on two monitors. If the monitors differ in size, windows keep their size where they can, and windows that fill one monitor fill the other. Full-screen windows stay where they are.

Instead of dragging the icon all the way, you can throw it: pull it out of the bar and let go while the pointer moves fast towards the other monitor.

### Window jars

A jar puts a group of windows away into one icon, for example everything that belongs to a project. Choose **Put Windows in a Jar…** in the menu of the bar, give the jar a name and check the windows. They are minimized, and only the jar shows them. Click it, and they come back to where they were, on all monitors. Click it again to put them away; the jar then remembers their new places.

- Jars show on every bar. Right-click one to take single windows out, rename it, or break it, which brings its windows back and removes the jar.
- If an app was quit in the meantime, the jar opens it again and moves its windows into place. Which documents it shows is up to the app. A window that was closed while its app kept running does not come back.
- Jars survive a restart. For that, the titles and places of their windows are in the settings file.

### Window pairs

Pair the windows that belong together, such as the editor of a project and the browser window that shows it. While one of them is in front, a click on the app of the other goes to that very window. So the same Chrome icon opens another window for each project, and the icon of the editor leads back to the right one.

To pair two windows, drag the icon of one app onto the icon of the other, on the same bar or on that of another monitor. The other icon lights up when it is hit. If an app has several windows and none of them is in front, a menu asks which one is meant. **Unpair** in the menu of an app parts them, and **Pair with … Window** pairs a window with the one in front, which it names.

- A pair has a color. Its dot shows on the windows above the bar and below the icons of their apps. While a paired window is in front, the icons that a click leads through have only the dot of that pair.
- Icons can also be dragged into another order. Let go on the middle of another icon to pair them. Go past its middle, and the two trade places.
- More windows can join, such as a terminal. A window is in one pair at a time, and only windows of different apps can be paired. If several windows of the clicked app are in the pair, the one that was in front last is meant.
- Everything else works as before: the app that you are in, windows without a pair, and labeled buttons, which stand for their own window. Point at an icon to choose any of its windows.
- A minimized partner is restored. A partner on another monitor is meant only if the app has no window on this one.
- The number keys go to the partner first, and then on through the other windows.
- When you keep switching between the same two windows, six times within ten minutes, MacStart suggests pairing them, once. It does so only if one of the apps has several windows. This can be turned off.
- Pairs survive a restart. For that, the titles of their windows are in the settings file. If an app was quit, its window is found again by its title, unless several have the same one. Closing a window while its app keeps running takes it out of the pair.
- In apps where macOS treats each tab as a window of its own, such as Terminal, a pair belongs to the tab.

### Heat and cobwebs

The icon of an app glows when it keeps the processor busy: from 40% of a core, and the most at two and a half cores. Helper processes count for their app. Its menu shows the exact number. Icons that have nearly faded from disuse get cobwebs, which go away when you use the app.

### Memory, processor and disks

The right end shows free and total space in blue meters. The fill shows the fraction used. There is one meter for the startup disk (Mac) and one for each local drive mounted under `/Volumes`. The Up row shows time since the Mac started, including sleep. Disk figures use decimal units and refresh about once a minute while the bar is active. Both disks and uptime share the settings below with the left end and may be clipped or hidden when space is tight.

The left end of the bar on the primary monitor, or on all of them if you like, shows two lines of statistics, with meters as in htop:

| | Meaning |
|---|---|
| Mem | memory in use and installed, counted like **Memory Used** in Activity Monitor: files that are only cached are left out |
| Swp | swap space in use, and how much macOS has set aside so far |
| CPU | how busy all cores together were since the last look, usually over 10 seconds; 100% means that every core is busy |
| App | the memory of MacStart itself |

- CPU is an average, so a short spike does not make it jump. Which app is behind it shows in the glow of its icon.
- The numbers are read about every 10 seconds, together with everything else that nobody announces. No other process is asked for them.
- Centered icons move aside if they would reach the statistics. If the bar gets too full for both, the statistics go.

### Surfing penguin

Magnified icons make a wave that follows the pointer. Water rises behind them, and a small penguin rides it on a surfboard. He is as large as the icon below him.

- Move slowly, and he balances. Move fast, and he does a backflip.
- Click an app, and he cheers with a little heart.
- Stop moving, and he falls asleep on the icon that you point at. After six seconds of sleep nothing moves any more, to save energy.
- The faster you move, the rougher the water. A click or a backflip makes it splash, and it is calm while he sleeps.
- He goes when the pointer leaves the bar, and the water with him. Pointing at him is like pointing at the icon, and the flyout opens above him.
- He needs magnification, so he does not come to bars that show labels. He also stays away while **Reduce motion** is on in System Settings.

### Tell me when it's done

Choose **Tell Me When It's Done** for a window. An eye marks its app. When the window has changed and then been quiet for a while, the icon jumps and gets a green check mark, until you turn to the app. A watched window that closes by itself is done, too.

- A blinking cursor does not count as a change, and neither does switching to another app.
- Something that always moves, such as an ad, keeps a window from ever being done. Pin the part that matters to the bar and watch that piece instead.
- Many apps stop drawing while they are completely covered, and minimized windows cannot be seen at all. Leave a bit of the window visible.

### Earlier window layouts

Scroll up over the empty part of the bar. A map shows where the windows were, and they move there when you pause. Scroll down to come forward again. The first notch only opens the map. Layouts that lasted at least two seconds are kept, up to 100, until MacStart quits. Closed windows do not come back, and the order of overlapping windows is not restored.

### Pieces of windows

Choose **Pin a Piece to the Bar…** and drag over a part of the window. The bar then shows that part live, updated once a second. When the window is resized, the piece stays with the edges it was closest to. It fades while the window cannot be seen, and goes away with the window or when MacStart quits.

### Dust

Icons fade when you have not used their app for some hours. Only time that you spend at the Mac counts, and it starts again when MacStart does. **Quit Unused Apps…** lists the apps that have faded completely and quits them if you agree. It leaves out Finder and apps that are watched or have a piece on the bar.

### Hiding the macOS Dock

Until you hide the Dock, the bar sits just above it. **Hide the macOS Dock** in the settings makes the Dock auto-hide with a delay of a day. The Dock process has to keep running, because it also provides Mission Control and the app switcher. MacStart restores your Dock settings when it quits. If it was killed before it could, run:

```sh
dist/MacStart.app/Contents/MacOS/macstart --restore-dock
```

## Settings

Right-click an app or an empty part of the bar and choose **MacStart Settings…**, or open MacStart again while it is running. The window has three pages: **General**, **Appearance** and **Extras**. Changes apply at once.

| Setting | Default | Meaning |
|---|---|---|
| Bar height | 48 pt | 32 to 96; icons scale with it |
| Gap to screen edges | 6 pt | below the bar and at its ends; 0 to 24 |
| Icon size | 28 pt | at most 12 pt less than the height |
| Magnification | 1.8× | how much icons grow under the pointer; 1 turns it off; bars that show labels do not magnify |
| Background color | Automatic | follows the light or dark appearance, or a color of your own; lower the transparency to make it stronger |
| Background transparency | 80% | 0% is solid, 100% leaves only the outline |
| Outline color | Automatic | a light and a dark line that show on any background, or one line in a color of your own |
| Outline opacity | 35% | 0% hides the outline, 100% is solid |
| Corner rounding | 70% | 0% is square, 100% makes the ends half circles |
| Icon position | Center | or against the left edge |
| Combine windows | Always | one button per app; **When full** and **Never** label each window |
| Always show | only what is pinned | a box each for System Settings and Photos; a checked app is pinned next to the folders, so it shows without running |
| Number keys | ⌃⌥ | the modifiers that act on a button with a digit; or ⌥, ⌥⌘ or off |
| Unused icons fade after | 4 h | they start to fade after a quarter of that; 0 is never |
| Done when quiet for | 10 s | how long a watched window must not change; 3 to 60 |
| Window jars | on | turning it off hides the jars but keeps them; their windows show as minimized |
| Throw icons to other monitors | on | dragging them there always works |
| Busy apps glow | on | |
| Cobwebs on forgotten apps | on | needs a time after which unused icons fade |
| Penguin surfs on magnified icons | on | with the water; needs magnification |
| Count tabs and windows | on | the gray numbers; the red badges stay |
| Memory and processor use | on | the statistics at both ends of the bar on the primary monitor |
| Memory and processor use on all monitors | off | shows them on every bar; needs the setting above |
| Suggest windows to pair | on | asks when you keep switching between the same two windows; pairs work either way |

The window also has the pins, zoomed windows, macOS Dock, login and permission settings. Everything is stored in `~/Library/Application Support/MacStart/config.toml`.

## How it works

| Module | Role |
|---|---|
| `model.rs`, `layout.rs` | The rules: which surfaces are real windows, which monitor they belong to, what a click means. No OS calls; unit tested. |
| `platform/worker.rs` | A thread that takes snapshots and acts on windows. Accessibility calls block until the other app answers, so they never run on the main thread. |
| `platform/window_server.rs`, `platform/ax.rs` | The window list, Spaces and Accessibility. |
| `platform/tabs.rs` | How many tabs each window has, and when to count them again. |
| `platform/dock.rs`, `platform/files.rs`, `platform/thumbnails.rs` | The macOS Dock, folders and the Trash, and pictures of windows. |
| `platform/cpu.rs` | How much processor time each process has used. |
| `platform/system.rs` | Memory, processor use and local disk space. |
| `platform/hotkeys.rs` | Shortcuts that work in every app, through Carbon's hot keys. They need no permission. |
| `carry.rs`, `watch.rs`, `rewind.rs`, `slices.rs`, `dust.rs`, `places.rs`, `launches.rs`, `jars.rs`, `heat.rs`, `numbers.rs`, `pairs.rs`, `penguin.rs`, `stats.rs` | One feature each: its rules, which are unit tested, and what the controller does with them. |
| `ui/` | The bar, flyout, menus and settings window, made with AppKit. |
| `app.rs` | The controller that ties them together. |

The window server tells MacStart when windows change, so it hardly does anything while nothing happens. Badges, tabs, busy apps, memory and the Trash are not announced. It looks at those every 10 seconds, and at the list of all windows once a minute, just to be safe. If the announcements are not available, it looks at everything twice a second instead. The window server does not announce new titles. They are read again when the pointer comes to a bar, and while windows can have labels every app is asked to announce its own through Accessibility; those that cannot are asked every 10 seconds. The bar is made of layers that the window server puts together, and icons are drawn once per size. The settings window, the flyout and the other panels only take memory while they are in use.

To save energy, MacStart looks only once a minute while nobody is at the Mac or a full-screen window hides every bar, and not at all while the monitors sleep, unless it is watching a window. What nobody waits for runs on the efficiency cores. In Low Power Mode, magnification moves in half as many steps. A solid background, with a transparency of 0%, also spares the window server from computing the glass.

A few functions are private to Apple: `_AXUIElementGetWindow`, `CGSCopySpacesForWindows`, `CGSCopyManagedDisplaySpaces` (with `CGSMainConnectionID`), `SLSRegisterConnectionNotifyProc` and `SLSRequestNotificationsForWindows` (with `SLSMainConnectionID`), `responsibility_get_pid_responsible_for_pid`, and `CoreDockSendNotification`. They are looked up at run time, and MacStart does without them if they disappear. They rule out the App Store.

```sh
cargo test
target/debug/macstart --dump          # what each bar would show, as text
target/debug/macstart --render DIR    # the bars, the penguin and the settings window as PNG files
```

`MACSTART_CONFIG=/some/file.toml` uses another settings file. The app's icon is `resources/icon.svg`; run `scripts/icon.sh` after changing it.

## License

[MIT](LICENSE)
