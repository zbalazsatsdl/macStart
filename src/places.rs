//! Folders and the Trash at the end of the bar.

use std::path::{Path, PathBuf};
use std::ptr::NonNull;
use std::thread;
use std::time::Duration;

use block2::RcBlock;
use objc2_app_kit::{
    NSAlert, NSAlertFirstButtonReturn, NSApplication, NSModalResponseOK, NSOpenPanel, NSWorkspace,
};
use objc2_foundation::{NSArray, NSDictionary, NSError, NSFileManager, NSString, NSURL, ns_string};

use crate::app::{Controller, later};
use crate::config::Config;
use crate::layout::{Item, Kind};
use crate::model::DisplayId;
use crate::platform::{dock, files};
use crate::ui::menu::{self, Action, Entry};

/// How many things a folder's menu lists.
const LISTED: usize = 20;

/// The folders to start with: those in the Dock, or else Downloads.
pub fn first_folders() -> Vec<String> {
    let folders = dock::pinned_folders();
    if !folders.is_empty() {
        return folders;
    }
    let home = std::env::home_dir().unwrap_or_default();
    vec![home.join("Downloads").to_string_lossy().into_owned()]
}

/// The buttons for the folders that exist, and for the Trash.
pub fn resolve(config: &Config) -> Vec<Item> {
    let files = NSFileManager::defaultManager();
    let folders = config.folders.clone().unwrap_or_else(first_folders);
    let mut out: Vec<Item> = folders
        .iter()
        .filter(|path| Path::new(path).is_dir())
        .map(|path| {
            Item::folder(path, &files.displayNameAtPath(&NSString::from_str(path)).to_string())
        })
        .collect();
    if config.trash {
        out.push(Item::trash(files::has_contents(&files::trash())));
    }
    out
}

/// What happens to things that are dropped on a place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fate {
    Move,
    Copy,
    Trash,
}

/// What a drop would do, given what the app that the things come from allows.
pub fn on_drop(kind: Kind, may_move: bool, may_copy: bool, same_volume: bool) -> Option<Fate> {
    match kind {
        Kind::Trash { .. } => may_move.then_some(Fate::Trash),
        Kind::Folder if may_move && same_volume => Some(Fate::Move),
        Kind::Folder if may_copy => Some(Fate::Copy),
        Kind::Folder if may_move => Some(Fate::Move),
        _ => None,
    }
}

fn url(path: &str) -> objc2::rc::Retained<NSURL> {
    NSURL::fileURLWithPath(&NSString::from_str(path))
}

impl Controller {
    /// Something about the folders has changed.
    fn update_places(&self) {
        self.places.replace(resolve(&self.config.borrow()));
        self.update_items();
    }

    /// Nobody announces that the Trash was filled or emptied.
    pub fn check_trash(&self) {
        let full = files::has_contents(&files::trash());
        let news = {
            let mut places = self.places.borrow_mut();
            let trash = places.iter_mut().find(|i| matches!(i.kind, Kind::Trash { .. }));
            trash.is_some_and(|trash| {
                let now = Item::trash(full);
                std::mem::replace(trash, now.clone()) != now
            })
        };
        if news {
            self.update_items();
        }
    }

    pub fn open_file(&self, path: &str) {
        NSWorkspace::sharedWorkspace().openURL(&url(path));
    }

    pub fn open_trash(&self) {
        self.open_file(&files::trash().to_string_lossy());
    }

    /// Shows what is new in a folder. Looking inside can take a while, not least
    /// because macOS may ask the user first.
    pub fn list_folder(&self, display: DisplayId, item: &Item) {
        let Some(path) = item.path.clone() else { return };
        let id = item.id.clone();
        thread::spawn(move || {
            let list = files::newest(&path, LISTED);
            later(Duration::ZERO, move |app| app.show_folder(display, &id, path, list));
        });
    }

    fn show_folder(
        &self,
        display: DisplayId,
        id: &str,
        path: String,
        list: Result<Vec<String>, String>,
    ) {
        let Some(view) = self.view(display) else { return };
        let Some((x, y)) = view.menu_point(id) else { return };
        let mut entries = vec![Entry::new("Open in Finder", Action::OpenFile(path))];
        entries.push(Entry::Separator);
        match list {
            Ok(list) if list.is_empty() => entries.push(Entry::Note("Empty".to_owned())),
            Ok(list) => entries.extend(list.into_iter().map(Entry::File)),
            Err(e) => entries.push(Entry::Note(e)),
        }
        self.close_flyout();
        view.calm();
        menu::show(entries, &view, x, y);
    }

    pub fn add_folder(&self) {
        let panel = NSOpenPanel::openPanel(self.mtm);
        panel.setCanChooseDirectories(true);
        panel.setCanChooseFiles(false);
        panel.setAllowsMultipleSelection(true);
        panel.setPrompt(Some(ns_string!("Add to Bar")));
        // As for the settings window.
        #[expect(deprecated)]
        NSApplication::sharedApplication(self.mtm).activateIgnoringOtherApps(true);
        if panel.runModal() != NSModalResponseOK {
            return;
        }
        let chosen: Vec<String> =
            panel.URLs().iter().filter_map(|u| Some(u.path()?.to_string())).collect();
        self.edit_folders(|folders| {
            for path in chosen {
                if !folders.contains(&path) {
                    folders.push(path);
                }
            }
        });
    }

    pub fn edit_folders(&self, change: impl FnOnce(&mut Vec<String>)) {
        let mut folders = self.config.borrow().folders.clone().unwrap_or_else(first_folders);
        change(&mut folders);
        self.config.borrow_mut().folders = Some(folders);
        self.save();
        self.update_places();
    }

    pub fn show_trash(&self, show: bool) {
        self.config.borrow_mut().trash = show;
        self.save();
        self.update_places();
    }

    /// Asks first, since this cannot be undone.
    pub fn empty_trash(&self) {
        let alert = NSAlert::new(self.mtm);
        alert.setMessageText(ns_string!("Empty the Trash?"));
        alert.setInformativeText(ns_string!(
            "Everything in it is deleted for good. This cannot be undone."
        ));
        alert.addButtonWithTitle(ns_string!("Empty Trash")).setHasDestructiveAction(true);
        alert.addButtonWithTitle(ns_string!("Cancel"));
        NSApplication::sharedApplication(self.mtm).activate();
        if alert.runModal() != NSAlertFirstButtonReturn {
            return;
        }
        thread::spawn(|| {
            let result = files::empty_trash();
            later(Duration::ZERO, move |app| {
                app.check_trash();
                if let Err(e) = result {
                    app.complain("The Trash could not be emptied.", &e.to_string());
                }
            });
        });
    }

    /// Files were dropped on a folder or on the Trash.
    pub fn dropped(&self, item: &Item, what: Vec<PathBuf>, how: Fate) {
        if how == Fate::Trash {
            let urls: Vec<_> = what.iter().map(|p| url(&p.to_string_lossy())).collect();
            let done = RcBlock::new(|_: NonNull<NSDictionary<NSURL, NSURL>>, e: *mut NSError| {
                // SAFETY: null, or an error that is valid during the call.
                let e = unsafe { e.as_ref() }.map(|e| e.localizedDescription().to_string());
                later(Duration::ZERO, move |app| {
                    app.check_trash();
                    if let Some(e) = e {
                        app.complain("Not everything could be moved to the Trash.", &e);
                    }
                });
            });
            NSWorkspace::sharedWorkspace()
                .recycleURLs_completionHandler(&NSArray::from_retained_slice(&urls), Some(&done));
            return;
        }
        let Some(folder) = item.path.clone().map(PathBuf::from) else { return };
        thread::spawn(move || {
            let copy = how == Fate::Copy;
            let failed: Vec<String> =
                what.iter().filter_map(|p| files::put(p, &folder, copy).err()).collect();
            if !failed.is_empty() {
                later(Duration::ZERO, move |app| {
                    let verb = if copy { "copied" } else { "moved" };
                    app.complain(&format!("Not everything could be {verb}."), &failed.join("\n"));
                });
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drops_move_within_a_volume_and_copy_between_them() {
        assert_eq!(on_drop(Kind::Folder, true, true, true), Some(Fate::Move));
        assert_eq!(on_drop(Kind::Folder, true, true, false), Some(Fate::Copy));
        assert_eq!(on_drop(Kind::Folder, false, true, true), Some(Fate::Copy));
        assert_eq!(on_drop(Kind::Folder, true, false, false), Some(Fate::Move));
        assert_eq!(on_drop(Kind::Folder, false, false, true), None);
        let trash = Kind::Trash { full: false };
        assert_eq!(on_drop(trash, true, true, false), Some(Fate::Trash));
        assert_eq!(on_drop(trash, false, true, true), None, "a copy is not a removal");
        assert_eq!(on_drop(Kind::App, true, true, true), None);
    }
}
