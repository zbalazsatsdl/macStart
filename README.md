# MacStart

A Windows 11 style taskbar for macOS 27, written in Rust, with the glass and the magnification of the Dock. It replaces the Dock with one bar **per monitor**, and each bar shows the apps that have a window **on that monitor**.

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
| Accessibility | raising, minimizing and closing single windows; window titles; telling which windows are minimized; badges; keeping zoomed windows above the bar; opening Spotlight; moving windows to other monitors; going back to earlier layouts | clicks act on whole apps, and which apps are minimized is a guess |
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
| Click a minimized app, after the separator | restores its window, or shows them to choose from if there are several |
| Click an app with no window here | opens it, or brings it forward if it is running |
| Point at an app | magnifies it, like the Dock, and shows its windows; each can be closed from there |
| Click a folder | lists the 20 things that were added to it last |
| Click the Trash | opens it in Finder; right-click to empty it |
| Drop files on a folder or the Trash | moves them there; onto another volume they are copied, as in Finder |
| Drag a pinned app | reorders the pins |
| Drag an app to another monitor | moves its windows there |
| Scroll over an empty part of the bar | goes back to earlier window layouts |
| Click a pinned piece of a window | shows that window |
| Right-click an app, or a window above it | everything below for its windows, and pin or unpin, hide, close, quit |
| Right-click an empty part of the bar, or the MacStart button | swap monitors, quit unused apps, add folders, show the Trash, MacStart settings, quit |
| Click the right end of the bar | shows the desktop |

- The bar has the rounded corners of the Dock, but spans the whole monitor. A colored line marks the active app.
- Minimized windows have their own icons after a separator, one for each app. They are smaller and paler, with an orange minus sign. A pinned app keeps its usual place as well.
- A window that spans monitors belongs to the one showing most of it. Windows in other Spaces and minimized windows count too.
- An app that runs without any window (often Finder) has no monitor, so it appears on the primary one.
- An icon bounces while its app is starting.
- Pinned apps, folders and the Trash appear on every bar. This can be limited to the primary monitor. The MacStart button is always on every bar.
- The first folders are those in the Dock, or Downloads if there are none. Right-click one to remove it or to add another.
- The bar does not cover full-screen apps.

### Moving windows between monitors

Drag an app's icon out of the bar and let go anywhere on another monitor. Its windows from this monitor move there and keep their place. **Swap Windows Between Monitors** trades everything that is visible on two monitors. If the monitors differ in size, windows keep their size where they can, and windows that fill one monitor fill the other. Full-screen windows stay where they are.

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

Right-click an app or an empty part of the bar and choose **MacStart Settings…**, or open MacStart again while it is running. Changes apply at once.

| Setting | Default | Meaning |
|---|---|---|
| Bar height | 48 pt | 32 to 96; icons scale with it |
| Gap to screen edges | 6 pt | below the bar and at its ends; 0 to 24 |
| Icon size | 28 pt | at most 12 pt less than the height |
| Magnification | 1.8× | how much icons grow under the pointer; 1 turns it off |
| Background color | Automatic | follows the light or dark appearance, or a color of your own; lower the transparency to make it stronger |
| Background transparency | 80% | 0% is solid, 100% leaves only the outline |
| Outline color | Automatic | a light and a dark line that show on any background, or one line in a color of your own |
| Outline opacity | 35% | 0% hides the outline, 100% is solid |
| Corner rounding | 70% | 0% is square, 100% makes the ends half circles |
| Icon position | Center | or against the left edge |
| Unused icons fade after | 4 h | they start to fade after a quarter of that; 0 is never |
| Done when quiet for | 10 s | how long a watched window must not change; 3 to 60 |

The window also has the pins, zoomed windows, macOS Dock, login and permission settings. Everything is stored in `~/Library/Application Support/MacStart/config.toml`.

## How it works

| Module | Role |
|---|---|
| `model.rs`, `layout.rs` | The rules: which surfaces are real windows, which monitor they belong to, what a click means. No OS calls; unit tested. |
| `platform/worker.rs` | A thread that takes snapshots and acts on windows. Accessibility calls block until the other app answers, so they never run on the main thread. |
| `platform/window_server.rs`, `platform/ax.rs` | The window list, Spaces and Accessibility. |
| `platform/dock.rs`, `platform/files.rs`, `platform/thumbnails.rs` | The macOS Dock, folders and the Trash, and pictures of windows. |
| `carry.rs`, `watch.rs`, `rewind.rs`, `slices.rs`, `dust.rs`, `places.rs`, `launches.rs` | One feature each: its rules, which are unit tested, and what the controller does with them. |
| `ui/` | The bar, flyout, menus and settings window, made with AppKit. |
| `app.rs` | The controller that ties them together. |

The window server tells MacStart when windows change, so it does nothing while nothing happens. It also looks at everything every 5 seconds, just to be safe. If those announcements are not available, it looks twice a second instead. Window titles are read again when the pointer comes to a bar, because nobody announces them. The bar is made of layers that the window server puts together, and icons are drawn once per size. The settings window, the flyout and the other panels only take memory while they are in use.

A few functions are private to Apple: `_AXUIElementGetWindow`, `CGSCopySpacesForWindows`, `CGSCopyManagedDisplaySpaces` (with `CGSMainConnectionID`), `SLSRegisterConnectionNotifyProc` and `SLSRequestNotificationsForWindows` (with `SLSMainConnectionID`), and `CoreDockSendNotification`. They are looked up at run time, and MacStart does without them if they disappear. They rule out the App Store.

```sh
cargo test
target/debug/macstart --dump          # what each bar would show, as text
target/debug/macstart --render DIR    # the bars as PNG files
```

`MACSTART_CONFIG=/some/file.toml` uses another settings file. The app's icon is `resources/icon.svg`; run `scripts/icon.sh` after changing it.

## License

[MIT](LICENSE)
