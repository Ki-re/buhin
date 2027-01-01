//! A store that another process writes to.

use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use buhin_core::op::{CallMeta, Idempotency, Op, OpKind, Paths, Tx};
use buhin_core::ops::bom::{BomGetInput, BomRemoveLinesOutput};
use buhin_core::{Buhin, Error, Result};

use super::http::Site;

/// Holds the only write transaction of a store.
struct Hold;

thread_local! {
    static HELD: std::cell::RefCell<Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>> =
        const { std::cell::RefCell::new(None) };
}

impl Op for Hold {
    const NAME: &'static str = "test_hold";
    const DESCRIPTION: &'static str = "Holds the write lock until the test has its answers.";
    const KIND: OpKind = OpKind::Write {
        idempotency: Idempotency::Optional,
    };
    const PATHS: Paths = Paths::None;
    type Input = BomGetInput;
    type Output = BomRemoveLinesOutput;
    type Prepared = ();

    fn run(_: &Tx<'_>, _: &BomGetInput, (): ()) -> Result<BomRemoveLinesOutput> {
        let (held, done) = HELD.take().unwrap();
        held.send(()).unwrap();
        let _ = done.recv();
        Err(Error::invalid_input("project", "nothing to save"))
    }
}

/// Runs something while another process writes to the store.
pub fn while_busy<T>(site: &Site, act: impl FnOnce() -> T) -> T {
    let (held, is_held) = mpsc::channel();
    let (done, is_done) = mpsc::channel();
    let home = site.home().clone();
    let holder = thread::spawn(move || {
        HELD.set(Some((held, is_done)));
        let input = BomGetInput {
            project: "lamp".into(),
            builds: 1,
            currency: None,
        };
        let meta = CallMeta {
            actor: "test".into(),
            idempotency_key: None,
            stand_in: None,
        };
        Buhin::open(&home)
            .unwrap()
            .run::<Hold>(input, &meta)
            .unwrap_err()
    });
    is_held.recv_timeout(Duration::from_secs(20)).unwrap();
    let result = act();
    drop(done);
    holder.join().unwrap();
    result
}
