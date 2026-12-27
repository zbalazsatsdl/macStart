# Working on MacStart

A Windows 11 style taskbar for macOS 27, in Rust with AppKit through `objc2`. `README.md` says what it does for the user and has a table of all modules under "How it works". Keep both up to date with the code.

## Commands

```sh
cargo fmt --check
cargo clippy --all-targets       # has to be free of warnings
cargo test
target/debug/macstart --dump     # what each bar would show, as text
target/debug/macstart --render DIR   # the bars, the flyout and the settings as PNG files
scripts/bundle.sh                # builds and signs dist/MacStart.app
```

- `--dump` and `--render` do not disturb a running MacStart. From a terminal they usually lack Accessibility, so titles, tabs, badges and minimized windows are missing.
- Accessibility goes with the code signature. `scripts/bundle.sh` signs with the first certificate in the keychain; an ad-hoc build loses the permission every time.
- The app hides the Dock and resizes windows. To try something next to a running copy, set `MACSTART_CONFIG` to a settings file of its own with `hide_system_dock = false`, `keep_windows_clear = false` and `number_keys = "off"`. Only one copy with the same bundle identifier starts.
- Quit it with SIGTERM or from its menu, never with SIGKILL: only a normal quit brings the Dock back. `macstart --restore-dock` repairs that.

## Where things go

- `model.rs` and `layout.rs` hold the rules and make no OS calls. Each feature has a file of its own with its rules, their tests, and an `impl Controller` with what the app does about them.
- `platform/` is everything that talks to macOS or other apps, `ui/` is AppKit, and `app.rs` ties them together.
- Put decisions into plain functions that take the time and the state as arguments, so that they can be tested without macOS. Tests are named after the behavior they describe.

## Rules

- **Accessibility calls block** until the other app answers. They belong on the worker thread (`platform/worker.rs`), never on the main thread.
- **No `RefCell` borrow across a call that shows, closes or moves something.** AppKit calls back into the controller at almost any point.
- Private functions are looked up with `private_symbol`, and everything has to work without them. List new ones in the README.
- Every `unsafe` has a `SAFETY` comment.
- New settings need a default, a range in `Config::sanitize`, a control in `ui/settings.rs` and a row in the README's table. Old settings files must keep loading.
- Comments and texts are plain, short English and say why, not what.

## Energy

MacStart runs all day, so what it does while nobody uses it matters most. Calls to other processes cost more than they seem: they wake the other side as well.

- **React, do not poll.** The window server announces changes of windows (`platform/events.rs`), `NSWorkspace` those of apps. What nobody announces, such as badges, tabs, heat and the Trash, is read by `Controller::tick`. Do not add timers; use `tick`, or `later` for something that happens once.
- **The clock has paces** (`Controller::set_pace`): 10 s usually, 60 s while nobody is there or no bar can be seen, and none while the monitors sleep. Do not assume that a tick comes at a fixed interval; measure the time that has passed.
- **A quiet tick does not list the windows.** `Observation::quiet` means that nothing was announced, and the worker then uses its last list for up to a minute.
- **Ask once.** Get several Accessibility attributes with `Element::attributes`. `NSRunningApplication` asks another process for every property, so check `is_app` first, and do not go through all processes more often than `observation` does.
- **Look at fewer things.** Tabs are counted again only if their bar has another number of children, and mostly in the app in front. An app that does not answer is asked less and less often.
- **Do not touch layers for nothing.** `ui/layers.rs` skips what is unchanged; go through it. Any change makes the window server put the bar together again. Animations have to end.
- **The worker runs on the efficiency cores**, except while it carries out something that the user did (`hurry`).

To measure a change, run the old and the new build at the same time, so that both see the same windows, and compare processor time, wakeups and energy from `proc_pid_rusage`. Check that the pointer is not over one of them: magnifying icons costs far more than everything else.
