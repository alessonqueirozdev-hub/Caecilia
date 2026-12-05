// SPDX-License-Identifier: Apache-2.0
// Copyright (c) 2026 Alesson Queiroz and the Caecilia contributors.

//! The system's dialog for opening an organ file, where an application
//! gives the console one: the standalone, whose console is a window of its
//! own. A console inside a plugin host has none, since the framework shows
//! its dialogs only for a window that runs its own loop (Manguebyte's
//! ADR 0030, part 4); there, as on a Linux desktop with no file dialog
//! service, the Organs page says where to put the file instead.
//!
//! The application serves the dialog on its main thread, the thread the
//! console runs on, as it serves the devices ([`crate::serve_devices`]).

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use manguebyte_window::{Dialogs, FileDialog, WindowError};

/// What the dialog for an organ file came back with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OrganChoice {
    /// The person chose this file.
    Chosen(PathBuf),
    /// The person chose nothing.
    Cancelled,
    /// There is no dialog to show here: a desktop with no file dialog
    /// service, or a console inside a plugin host.
    NoDialog,
    /// The dialog failed, for this reason.
    Failed(String),
}

/// What the application gives the console: it shows the dialog, starting
/// in the folder given if there is one, and says what was chosen.
type Service = Box<dyn FnMut(Option<&Path>) -> OrganChoice>;

thread_local! {
    static SERVICE: RefCell<Option<Service>> = const { RefCell::new(None) };
}

/// Let consoles opened on this thread open organ files through `service`.
/// Called by an application, on the thread its windows run on.
pub fn serve_organ_dialog(service: impl FnMut(Option<&Path>) -> OrganChoice + 'static) {
    SERVICE.with(|slot| *slot.borrow_mut() = Some(Box::new(service)));
}

/// Let consoles opened on this thread open organ files through the
/// system's dialog, shown for the window `dialogs` belongs to.
pub fn serve_organ_dialog_through(dialogs: Dialogs) {
    serve_organ_dialog(move |folder| choose(&dialogs, folder));
}

/// Stop serving the dialog on this thread.
pub fn stop_serving_organ_dialog() {
    SERVICE.with(|slot| slot.borrow_mut().take());
}

/// The dialog an organ is chosen with: organ files only, starting in
/// `folder`, if given.
pub fn organ_file_dialog(folder: Option<&Path>) -> FileDialog {
    let dialog = FileDialog::new()
        .with_title("Open an organ")
        .with_filter("Organ files", ["organ.json"]);
    match folder {
        Some(folder) => dialog.in_folder(folder),
        None => dialog,
    }
}

/// Show the dialog through `dialogs` and say what came of it.
fn choose(dialogs: &Dialogs, folder: Option<&Path>) -> OrganChoice {
    match dialogs.open_files(&organ_file_dialog(folder)) {
        Ok(Some(paths)) => paths
            .into_iter()
            .next()
            .map_or(OrganChoice::Cancelled, OrganChoice::Chosen),
        Ok(None) => OrganChoice::Cancelled,
        // No service to show it (no portal on Linux), or a window that
        // cannot show one (a console in a host).
        Err(
            WindowError::DialogService(_)
            | WindowError::Unavailable(_)
            | WindowError::Unsupported(_),
        ) => OrganChoice::NoDialog,
        Err(e) => OrganChoice::Failed(e.to_string()),
    }
}

/// Show the dialog, starting in `folder`; [`OrganChoice::NoDialog`] if this
/// thread does not serve it.
pub(crate) fn ask(folder: Option<&Path>) -> OrganChoice {
    SERVICE.with(|slot| {
        // A dialog asked for while one is open (it never should be: the
        // window takes no input then) is not shown rather than panicking.
        let Ok(mut slot) = slot.try_borrow_mut() else {
            return OrganChoice::Cancelled;
        };
        slot.as_mut()
            .map_or(OrganChoice::NoDialog, |service| service(folder))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use manguebyte_window::{DialogKind, Handled, PhysicalSize, Window, WindowCx, WindowOptions};

    fn window() -> (Window, manguebyte_window::Headless) {
        Window::headless(
            WindowOptions::new(PhysicalSize::new(10, 10)),
            |_: &WindowCx<'_>, _| Handled::Yes,
        )
        .expect("a headless window")
    }

    #[test]
    fn the_dialog_lists_organ_files_from_the_organs_folder() {
        let (window, headless) = window();
        let dialogs = window.dialogs();
        let folder = Path::new("organs");
        headless.answer_next_dialog(Some(vec![PathBuf::from("organs/St Aubin.organ.json")]));
        assert_eq!(
            choose(&dialogs, Some(folder)),
            OrganChoice::Chosen(PathBuf::from("organs/St Aubin.organ.json"))
        );
        let asked = headless.take_dialogs();
        assert_eq!(asked.len(), 1);
        assert_eq!(asked[0].kind, DialogKind::OpenFiles);
        let dialog = &asked[0].dialog;
        assert_eq!(dialog.filters.len(), 1);
        assert_eq!(dialog.filters[0].pattern(), "*.organ.json");
        assert_eq!(dialog.folder.as_deref(), Some(folder));
        assert!(!dialog.multiple);
        assert!(organ_file_dialog(None).folder.is_none());
    }

    #[test]
    fn cancelling_chooses_nothing_and_a_closed_window_fails() {
        let (window, headless) = window();
        let dialogs = window.dialogs();
        headless.answer_next_dialog(None);
        assert_eq!(choose(&dialogs, None), OrganChoice::Cancelled);
        drop(window);
        assert!(matches!(choose(&dialogs, None), OrganChoice::Failed(_)));
    }

    #[test]
    fn a_thread_that_serves_no_dialog_has_none() {
        stop_serving_organ_dialog();
        assert_eq!(ask(None), OrganChoice::NoDialog);
        serve_organ_dialog(|folder| {
            OrganChoice::Chosen(folder.unwrap_or(Path::new("none")).join("a.organ.json"))
        });
        assert_eq!(
            ask(Some(Path::new("here"))),
            OrganChoice::Chosen(PathBuf::from("here/a.organ.json"))
        );
        stop_serving_organ_dialog();
        assert_eq!(ask(None), OrganChoice::NoDialog);
    }
}
