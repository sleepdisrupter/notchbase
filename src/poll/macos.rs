//! An observer token that unregisters before releasing its callback.

use std::ptr::NonNull;

use block2::RcBlock;
use objc2::Message;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_foundation::{NSNotification, NSNotificationCenter, NSNotificationName, NSObjectProtocol};

use super::Wake;

pub struct Observation {
    center: Retained<NSNotificationCenter>,
    token: Retained<ProtocolObject<dyn NSObjectProtocol>>,
}

impl Observation {
    pub fn new(center: &NSNotificationCenter, name: &NSNotificationName, wake: Wake) -> Self {
        let block = RcBlock::new(move |_: NonNull<NSNotification>| wake());
        let token = unsafe { center.addObserverForName_object_queue_usingBlock(Some(name), None, None, &block) };
        Self { center: center.retain(), token }
    }
}

impl Drop for Observation {
    fn drop(&mut self) {
        unsafe { self.center.removeObserver(self.token.as_ref()) };
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use objc2_foundation::NSString;

    use super::*;

    #[test]
    fn notification_wakes_the_observer_until_it_is_dropped() {
        let count = Arc::new(AtomicUsize::new(0));
        let counting = Arc::clone(&count);
        let center = NSNotificationCenter::new();
        let name = NSString::from_str("notchbase-test-observation");
        let observer = Observation::new(
            &center,
            &name,
            Arc::new(move || {
                counting.fetch_add(1, Ordering::Relaxed);
            }),
        );
        let post = || unsafe { center.postNotificationName_object(&name, None) };
        post();
        assert_eq!(count.load(Ordering::Relaxed), 1);
        drop(observer);
        post();
        assert_eq!(count.load(Ordering::Relaxed), 1);
    }
}
