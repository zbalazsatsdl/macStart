//! Panels that only exist while they are needed. Each one takes megabytes, most
//! of that for its glass.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use objc2::MainThreadMarker;

pub trait Panel {
    fn new(mtm: MainThreadMarker) -> Self;
    fn is_visible(&self) -> bool;
}

pub struct Lazy<T> {
    mtm: MainThreadMarker,
    panel: RefCell<Option<Rc<T>>>,
    used: Cell<Instant>,
}

impl<T: Panel> Lazy<T> {
    pub fn new(mtm: MainThreadMarker) -> Self {
        Self { mtm, panel: RefCell::new(None), used: Cell::new(Instant::now()) }
    }

    /// The panel, which is made if there is none.
    pub fn get(&self) -> Rc<T> {
        self.used.set(Instant::now());
        self.panel.borrow_mut().get_or_insert_with(|| Rc::new(T::new(self.mtm))).clone()
    }

    /// The panel if there is one.
    pub fn existing(&self) -> Option<Rc<T>> {
        self.panel.borrow().clone()
    }

    /// Lets go of a hidden panel that was not used for a while. Returns whether
    /// it did.
    pub fn tidy(&self) -> bool {
        const KEEP: Duration = Duration::from_secs(20);
        let idle = self.used.get().elapsed() > KEEP
            && self.existing().is_some_and(|panel| !panel.is_visible());
        idle && self.panel.take().is_some()
    }
}
