#![cfg(feature = "effects")]

// Random graphs in the shape of effect_order.rs: a list effect cleans up
// its row owner when `present` turns false, as <For> or <Show> would.
// No effect under the row owner may run once the row has been removed.

use any_spawner::{CustomExecutor, Executor, PinnedFuture, PinnedLocalFuture};
use futures::{channel::oneshot, future::abortable};
use proptest::{
    prelude::*,
    sample::subsequence,
    test_runner::{Config, TestError, TestRunner},
};
use reactive_graph::{
    computed::{ArcAsyncDerived, ArcMemo, Memo},
    effect::{Effect, RenderEffect},
    owner::{LocalStorage, Owner, WeakOwner, on_cleanup},
    signal::{ArcRwSignal, ArcTrigger, RwSignal},
    traits::*,
};
use send_wrapper::SendWrapper;
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    panic::{AssertUnwindSafe, catch_unwind},
    rc::Rc,
    sync::{
        Arc, Mutex, Once,
        atomic::{AtomicBool, Ordering},
    },
    task::{Context, Wake, Waker},
};

#[derive(Debug, Clone, Copy)]
enum Carrier {
    Set,
    WriteUntrackedThenNotify,
    Trigger,
}

#[derive(Debug, Clone, Copy)]
enum Path {
    Direct,
    Memo(usize),
}

#[derive(Debug, Clone, Copy)]
enum Kind {
    Effect,
    RenderEffect,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Noise {
    Signal(usize),
    Trigger,
    Memo,
}

#[derive(Debug, Clone)]
struct Reader {
    kind: Kind,
    present: Option<Path>,
    noise: Vec<Noise>,
}

#[derive(Debug, Clone)]
struct Row {
    // owners between the removed row owner and this effect's owner
    below: usize,
    reader: Reader,
}

#[derive(Debug, Clone)]
struct Graph {
    carrier: Carrier,
    // every reader reaches `present` through one AsyncDerived, which is
    // what flips `removed` when it resolves
    through_async_derived: bool,
    // the second memo reads the first instead of `present`
    memo_chain: bool,
    memos_warmed_in_reverse: bool,
    list_depth: usize,
    list: Reader,
    rows: Vec<Row>,
    // an effect performs the removal when the harness asks for it
    removed_by_effect: bool,
}

#[derive(Debug, Clone, Copy)]
enum Change {
    Noise(usize),
    Trigger,
    Remove,
}

#[derive(Debug, Clone)]
struct Case {
    graph: Graph,
    // each followed by polling the executor
    before: Vec<Change>,
    // all applied before polling the executor
    tick: Vec<Change>,
}

#[derive(Clone)]
struct Present {
    carrier: Carrier,
    signal: RwSignal<bool>,
    trigger: ArcTrigger,
    flag: Arc<AtomicBool>,
}

impl Present {
    fn read(&self) -> bool {
        match self.carrier {
            Carrier::Trigger => {
                self.trigger.track();
                self.flag.load(Ordering::Relaxed)
            }
            _ => self.signal.get(),
        }
    }

    fn remove(&self) {
        match self.carrier {
            Carrier::Set => self.signal.set(false),
            Carrier::WriteUntrackedThenNotify => {
                *self.signal.write_untracked() = false;
                self.signal.notify();
            }
            Carrier::Trigger => {
                self.flag.store(false, Ordering::Relaxed);
                self.trigger.notify();
            }
        }
    }
}

// What the list and the rows treat as `present`.
#[derive(Clone)]
enum Truth {
    Present(Present),
    Derived(ArcAsyncDerived<bool>),
}

impl Truth {
    fn read(&self) -> bool {
        match self {
            Truth::Present(present) => present.read(),
            Truth::Derived(derived) => derived.get().unwrap_or(true),
        }
    }
}

struct Sources {
    present: Present,
    truth: Truth,
    memos: [Memo<bool>; 2],
    noise: [RwSignal<u32>; 2],
    trigger: ArcTrigger,
    noise_memo: Memo<u32>,
}

impl Sources {
    fn new(graph: &Graph, removed: Rc<Cell<bool>>) -> Self {
        let present = Present {
            carrier: graph.carrier,
            signal: RwSignal::new(true),
            trigger: ArcTrigger::new(),
            flag: Arc::new(AtomicBool::new(true)),
        };
        let truth = if graph.through_async_derived {
            Truth::Derived(ArcAsyncDerived::new_unsync({
                let present = present.clone();
                move || {
                    let present = present.read();
                    let removed = removed.clone();
                    async move {
                        if !present {
                            removed.set(true);
                        }
                        present
                    }
                }
            }))
        } else {
            Truth::Present(present.clone())
        };
        let first = Memo::new({
            let truth = truth.clone();
            move |_| truth.read()
        });
        let second = if graph.memo_chain {
            Memo::new(move |_| first.get())
        } else {
            let truth = truth.clone();
            Memo::new(move |_| truth.read())
        };
        if graph.memos_warmed_in_reverse {
            second.get_untracked();
        }
        first.get_untracked();
        second.get_untracked();
        let noise = [RwSignal::new(0), RwSignal::new(0)];
        let noise_memo = Memo::new(move |_| noise[0].get() + noise[1].get());
        Self {
            present,
            truth,
            memos: [first, second],
            noise,
            trigger: ArcTrigger::new(),
            noise_memo,
        }
    }

    // Returns whether the reader still sees the row as present.
    fn read(&self, reader: &Reader) -> bool {
        for noise in &reader.noise {
            match noise {
                Noise::Signal(i) => self.noise[*i].track(),
                Noise::Trigger => self.trigger.track(),
                Noise::Memo => self.noise_memo.track(),
            }
        }
        match reader.present {
            None => true,
            Some(Path::Direct) => self.truth.read(),
            Some(Path::Memo(i)) => self.memos[i].get(),
        }
    }
}

fn spawn(kind: Kind, mut f: impl FnMut() + 'static) {
    match kind {
        Kind::Effect => {
            Effect::new(move |_| f());
        }
        // As in a view, the render effect lives as long as its owner.
        Kind::RenderEffect => {
            let effect = RenderEffect::new(move |_| f());
            on_cleanup(move || drop(effect));
        }
    }
}

struct CleanUp(Owner);

impl Drop for CleanUp {
    fn drop(&mut self) {
        self.0.cleanup();
        Executor::poll_local();
    }
}

fn run(case: Case) -> Result<(), TestCaseError> {
    let Case {
        graph,
        before,
        tick,
    } = case;
    let root = Owner::new();
    root.set();
    let _clean_up = CleanUp(root.clone());

    let removed = Rc::new(Cell::new(false));
    let sources = Rc::new(Sources::new(&graph, removed.clone()));
    let remove: Rc<dyn Fn()> = {
        let sources = sources.clone();
        let removed = removed.clone();
        let through_async_derived = graph.through_async_derived;
        Rc::new(move || {
            if !through_async_derived {
                removed.set(true);
            }
            sources.present.remove();
        })
    };
    let start_removal = if graph.removed_by_effect {
        let go = RwSignal::new(false);
        let remove = remove.clone();
        Effect::new(move |_| {
            if go.get() {
                remove();
            }
        });
        Rc::new(move || go.set(true)) as Rc<dyn Fn()>
    } else {
        remove
    };

    let mut owners = vec![root.clone()];
    for _ in 0..graph.list_depth {
        owners.push(owners.last().unwrap().child());
    }
    let list_owner = owners.last().unwrap().clone();
    let mut row_owners = vec![list_owner.child()];
    for _ in 0..2 {
        row_owners.push(row_owners.last().unwrap().child());
    }

    let list_removed_row = Rc::new(Cell::new(false));
    list_owner.with(|| {
        let sources = sources.clone();
        let list = graph.list.clone();
        let row = row_owners[0].clone();
        let list_removed_row = list_removed_row.clone();
        spawn(list.kind, move || {
            if !sources.read(&list) {
                row.cleanup();
                list_removed_row.set(true);
            }
        });
    });

    let late_rows = Rc::new(RefCell::new(Vec::new()));
    for (i, row) in graph.rows.iter().enumerate() {
        row_owners[row.below].with(|| {
            let sources = sources.clone();
            let reader = row.reader.clone();
            let removed = removed.clone();
            let late_rows = late_rows.clone();
            spawn(reader.kind, move || {
                sources.read(&reader);
                if removed.get() {
                    late_rows.borrow_mut().push(i);
                }
            });
        });
    }
    Executor::poll_local();

    let apply = |write: Change| match write {
        Change::Noise(i) => sources.noise[i].update(|n| *n += 1),
        Change::Trigger => sources.trigger.notify(),
        Change::Remove => start_removal(),
    };
    for write in before {
        apply(write);
        Executor::poll_local();
    }
    for &write in &tick {
        apply(write);
    }
    Executor::poll_local();

    prop_assert!(list_removed_row.get(), "the list never removed the row");
    prop_assert!(
        late_rows.borrow().is_empty(),
        "rows {:?} ran after the row was removed",
        late_rows.borrow()
    );
    Ok(())
}

fn path() -> impl Strategy<Value = Path> {
    prop_oneof![Just(Path::Direct), (0..2usize).prop_map(Path::Memo)]
}

fn reader(
    present: BoxedStrategy<Option<Path>>,
) -> impl Strategy<Value = Reader> {
    let noise = subsequence(
        vec![
            Noise::Signal(0),
            Noise::Signal(1),
            Noise::Trigger,
            Noise::Memo,
        ],
        0..=4,
    );
    let kind = prop_oneof![Just(Kind::Effect), Just(Kind::RenderEffect)];
    (kind, present, noise).prop_map(|(kind, present, noise)| Reader {
        kind,
        present,
        noise,
    })
}

fn graph(async_derived: bool) -> impl Strategy<Value = Graph> {
    let carrier = prop_oneof![
        Just(Carrier::Set),
        Just(Carrier::WriteUntrackedThenNotify),
        Just(Carrier::Trigger),
    ];
    let list = reader(path().prop_map(Some).boxed());
    let row = (0..=2usize, reader(proptest::option::of(path()).boxed()))
        .prop_map(|(below, reader)| Row { below, reader });
    (
        carrier,
        any::<bool>(),
        any::<bool>(),
        0..=2usize,
        list,
        proptest::collection::vec(row, 1..=3),
        any::<bool>(),
    )
        .prop_map(
            move |(
                carrier,
                memo_chain,
                memos_warmed_in_reverse,
                list_depth,
                list,
                rows,
                removed_by_effect,
            )| Graph {
                carrier,
                through_async_derived: async_derived,
                memo_chain,
                memos_warmed_in_reverse,
                list_depth,
                list,
                rows,
                removed_by_effect,
            },
        )
}

fn noise_write() -> impl Strategy<Value = Change> {
    prop_oneof![(0..2usize).prop_map(Change::Noise), Just(Change::Trigger)]
}

fn case(
    async_derived: bool,
    tick: impl Strategy<Value = Vec<Change>>,
) -> impl Strategy<Value = Case> {
    (
        graph(async_derived),
        proptest::collection::vec(noise_write(), 0..=2),
        tick,
    )
        .prop_map(|(graph, before, tick)| Case {
            graph,
            before,
            tick,
        })
}

// Removal plus one or two other writes, in any order.
fn several_writes() -> impl Strategy<Value = Vec<Change>> {
    (proptest::collection::vec(noise_write(), 1..=2), 0..=2usize).prop_map(
        |(mut writes, at)| {
            writes.insert(at.min(writes.len()), Change::Remove);
            writes
        },
    )
}

fn check(strategy: impl Strategy<Value = Case>) {
    let mut runner = TestRunner::new(Config {
        cases: 96,
        failure_persistence: None,
        ..Config::default()
    });
    match runner.run(&strategy, run) {
        Ok(()) => {}
        Err(TestError::Fail(reason, case)) => {
            panic!("{reason}\nminimal case: {case:#?}")
        }
        Err(e) => panic!("{e}"),
    }
}

#[test]
fn single_write_through_signals_triggers_and_memos() {
    _ = Executor::init_futures_executor();
    check(case(false, Just(vec![Change::Remove])));
}

#[test]
fn single_write_through_async_derived() {
    _ = Executor::init_futures_executor();
    check(case(true, Just(vec![Change::Remove])));
}

#[test]
fn several_writes_before_polling() {
    _ = Executor::init_futures_executor();
    check(case(false, several_writes()));
}

// Polls one woken task at a time, oldest or most recently woken first.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Order {
    Fifo,
    NewestFirst,
}

struct Tasks {
    order: Order,
    tasks: RefCell<Vec<Option<PinnedLocalFuture<()>>>>,
    woken: Arc<Mutex<VecDeque<usize>>>,
    polling: Cell<bool>,
}

struct Wakeup {
    task: usize,
    order: Order,
    woken: Arc<Mutex<VecDeque<usize>>>,
}

impl Wake for Wakeup {
    fn wake(self: Arc<Self>) {
        let mut woken = self.woken.lock().unwrap();
        match self.order {
            Order::Fifo if woken.contains(&self.task) => {}
            Order::Fifo => woken.push_back(self.task),
            Order::NewestFirst => {
                woken.retain(|task| *task != self.task);
                woken.push_back(self.task);
            }
        }
    }
}

impl Tasks {
    // Returns whether a task was woken.
    fn poll_one(&self) -> bool {
        let task = {
            let mut woken = self.woken.lock().unwrap();
            match self.order {
                Order::Fifo => woken.pop_front(),
                Order::NewestFirst => woken.pop_back(),
            }
        };
        let Some(task) = task else {
            return false;
        };
        let Some(mut fut) = self.tasks.borrow_mut()[task].take() else {
            return true;
        };
        let waker = Waker::from(Arc::new(Wakeup {
            task,
            order: self.order,
            woken: self.woken.clone(),
        }));
        if fut
            .as_mut()
            .poll(&mut Context::from_waker(&waker))
            .is_pending()
        {
            self.tasks.borrow_mut()[task] = Some(fut);
        }
        true
    }
}

struct Stepper(Rc<Tasks>);

impl CustomExecutor for Stepper {
    fn spawn(&self, fut: PinnedFuture<()>) {
        self.spawn_local(fut);
    }

    fn spawn_local(&self, fut: PinnedLocalFuture<()>) {
        let mut tasks = self.0.tasks.borrow_mut();
        tasks.push(Some(fut));
        self.0.woken.lock().unwrap().push_back(tasks.len() - 1);
    }

    fn poll_local(&self) {
        struct Done<'a>(&'a Cell<bool>);
        impl Drop for Done<'_> {
            fn drop(&mut self) {
                self.0.set(false);
            }
        }
        if self.0.polling.replace(true) {
            return;
        }
        let _done = Done(&self.0.polling);
        while self.0.poll_one() {}
    }
}

// The executor override is per thread, so each caller gets its own thread.
fn on_stepper(order: Order, test: impl FnOnce(&Tasks) + Send + 'static) {
    let result = std::thread::spawn(move || {
        let tasks = Rc::new(Tasks {
            order,
            tasks: Default::default(),
            woken: Default::default(),
            polling: Cell::new(false),
        });
        Executor::init_local_custom_executor(Stepper(tasks.clone())).unwrap();
        test(&tasks);
    })
    .join();
    if let Err(panic) = result {
        std::panic::resume_unwind(panic);
    }
}

#[test]
fn single_write_on_newest_first_executor() {
    on_stepper(Order::NewestFirst, |_| {
        check(case(false, Just(vec![Change::Remove])));
    });
}

#[test]
fn remote_parent_notification_precedes_already_scheduled_child() {
    on_stepper(Order::Fifo, |tasks| {
        let root = Owner::new();
        root.set();
        let present = ArcRwSignal::new(true);
        let selection = RwSignal::new(0);
        let row = root.child();
        Effect::new({
            let present = present.clone();
            let row = row.clone();
            move |_| {
                if !present.get() {
                    row.cleanup();
                }
            }
        });
        row.with(|| {
            Effect::new({
                let present = present.clone();
                move |_| {
                    selection.track();
                    assert!(present.get_untracked());
                }
            });
        });
        Executor::poll_local();

        selection.set(1);
        assert!(tasks.poll_one()); // relay schedules the flush
        std::thread::spawn(move || present.set(false))
            .join()
            .unwrap();
        Executor::poll_local();
        root.cleanup();
        Executor::poll_local();
    });
}

// The parent is notified from another thread while the flush runs an
// earlier effect, and still runs before the child queued behind it.
#[test]
fn remote_parent_notification_mid_flush_precedes_queued_child() {
    on_stepper(Order::Fifo, |_| {
        let root = Owner::new();
        root.set();
        let present = ArcRwSignal::new(true);
        let selection = RwSignal::new(0);
        let row = root.child();
        Effect::new({
            let present = present.clone();
            let row = row.clone();
            move |_| {
                if !present.get() {
                    row.cleanup();
                }
            }
        });
        Effect::new({
            let present = present.clone();
            move |_| {
                if selection.get() == 1 {
                    let present = present.clone();
                    std::thread::spawn(move || present.set(false))
                        .join()
                        .unwrap();
                }
            }
        });
        row.with(|| {
            Effect::new({
                let present = present.clone();
                move |_| {
                    selection.track();
                    assert!(present.get_untracked());
                }
            });
        });
        Executor::poll_local();

        selection.set(1);
        Executor::poll_local();
        root.cleanup();
        Executor::poll_local();
    });
}

// Effects under four owners (root, a above b, and c) that, while running,
// create effects above, beside or below themselves, dispose effects and
// owners, write, pause and resume; their cleanups create effects or write.
// No effect may run after its disposal or after it panicked, every live
// effect runs by the end of the tick it was created in, and every live
// effect sees the last write.

const PANIC: u32 = 1_000;
const MAX_EFFECTS: usize = 24;

#[derive(Debug, Clone, Copy)]
enum Place {
    Root,
    Beside,
    Below,
}

#[derive(Debug, Clone, Copy)]
enum Act {
    Create(Place),
    DisposeSelf,
    Dispose(usize),
    CleanupOwner(usize),
    CleanupEffectOwner(usize),
    Write(usize),
    Pause(usize),
    Resume(usize),
}

#[derive(Debug, Clone, Copy)]
enum CleanupAct {
    Create,
    Write(usize),
}

#[derive(Debug, Clone, Copy, Default)]
struct Spec {
    reads_memo: bool,
    // on which run
    act: Option<(u32, Act)>,
    on_cleanup: Option<CleanupAct>,
    // when the first signal is PANIC
    panics: bool,
}

#[derive(Debug, Clone, Copy)]
enum Step {
    Create(usize, Spec),
    Write(usize),
    // the effects that panic do so on this, and the memo on the second signal
    WritePanic(usize),
    Cleanup(usize),
    Poll,
    PollOne,
}

#[derive(Default)]
struct Record {
    handle: Cell<Option<Effect<LocalStorage>>>,
    beside: Option<WeakOwner>,
    owner: RefCell<Option<WeakOwner>>,
    disposed: Cell<bool>,
    panicked: Cell<bool>,
    runs: Cell<u32>,
    seen: Cell<(u32, u32)>,
    cleaned_up: Cell<bool>,
}

struct World {
    signals: [ArcRwSignal<u32>; 2],
    memo: ArcMemo<u32>,
    owners: [Owner; 4],
    effects: RefCell<Vec<Rc<Record>>>,
    errors: RefCell<Vec<String>>,
    paused: Cell<bool>,
    pauses: Cell<u32>,
    written: Cell<u32>,
    closing: Cell<bool>,
}

impl World {
    fn new() -> Rc<Self> {
        let root = Owner::new();
        root.set();
        let a = root.child();
        let b = a.child();
        let c = root.child();
        let signals = [ArcRwSignal::new(0), ArcRwSignal::new(0)];
        let memo = ArcMemo::new({
            let signal = signals[1].clone();
            move |_| {
                let value = signal.get();
                if value == PANIC {
                    panic!("intended: memo");
                }
                value
            }
        });
        Rc::new(World {
            signals,
            memo,
            owners: [root, a, b, c],
            effects: Default::default(),
            errors: Default::default(),
            paused: Cell::new(false),
            pauses: Cell::new(0),
            written: Cell::new(0),
            closing: Cell::new(false),
        })
    }

    fn error(&self, error: String) {
        self.errors.borrow_mut().push(error);
    }

    fn write(&self, signal: usize) {
        self.written.set(self.written.get() + 1);
        self.signals[signal].set(self.written.get());
    }

    // Under the current owner.
    fn create(self: &Rc<Self>, spec: Spec) {
        if self.closing.get() || self.effects.borrow().len() >= MAX_EFFECTS {
            return;
        }
        let record = Rc::new(Record {
            beside: Owner::current().map(|owner| owner.downgrade()),
            ..Default::default()
        });
        let index = self.effects.borrow().len();
        self.effects.borrow_mut().push(record.clone());
        let handle = Effect::new({
            let world = Rc::downgrade(self);
            let record = record.clone();
            move |_| {
                if let Some(world) = world.upgrade() {
                    world.run(&record, index, spec);
                }
            }
        });
        record.handle.set(Some(handle));
        let record = SendWrapper::new(record);
        on_cleanup(move || record.disposed.set(true));
    }

    fn run(self: &Rc<Self>, record: &Rc<Record>, index: usize, spec: Spec) {
        if record.disposed.get() {
            self.error(format!("effect {index} ran after its disposal"));
        }
        if record.panicked.get() {
            self.error(format!("effect {index} ran after it panicked"));
        }
        let run = record.runs.get() + 1;
        record.runs.set(run);
        *record.owner.borrow_mut() = Owner::current().map(|o| o.downgrade());

        record.panicked.set(true);
        let seen = (self.signals[0].get(), self.signals[1].get());
        if spec.reads_memo {
            self.memo.get();
        }
        if spec.panics && seen.0 == PANIC {
            panic!("intended: effect {index}");
        }
        record.panicked.set(false);
        record.seen.set(seen);

        if let Some(act) = spec.on_cleanup {
            let world = SendWrapper::new(Rc::downgrade(self));
            let record = SendWrapper::new(record.clone());
            on_cleanup(move || {
                if let Some(world) = world.upgrade()
                    && !record.cleaned_up.replace(true)
                {
                    match act {
                        CleanupAct::Create => world.create(Spec::default()),
                        CleanupAct::Write(signal) => world.write(signal),
                    }
                }
            });
        }
        if let Some((on_run, act)) = spec.act
            && on_run == run
        {
            self.perform(record, act);
        }
    }

    fn perform(self: &Rc<Self>, record: &Rc<Record>, act: Act) {
        let effect = |i: usize| {
            let effects = self.effects.borrow();
            effects[i % effects.len()].clone()
        };
        match act {
            Act::Create(Place::Root) => {
                self.owners[0].with(|| self.create(Spec::default()))
            }
            Act::Create(Place::Beside) => {
                if let Some(owner) =
                    record.beside.as_ref().and_then(WeakOwner::upgrade)
                {
                    owner.with(|| self.create(Spec::default()));
                }
            }
            Act::Create(Place::Below) => self.create(Spec::default()),
            Act::DisposeSelf => dispose(record),
            Act::Dispose(i) => dispose(&effect(i)),
            Act::CleanupOwner(i) => self.owners[i].cleanup(),
            Act::CleanupEffectOwner(i) => {
                let owner = effect(i).owner.borrow().clone();
                if let Some(owner) = owner.and_then(|owner| owner.upgrade()) {
                    owner.cleanup();
                }
            }
            Act::Write(signal) => self.write(signal),
            Act::Pause(i) => {
                self.paused.set(true);
                self.pauses.set(self.pauses.get() + 1);
                self.owners[i].pause();
            }
            Act::Resume(i) => self.owners[i].resume(),
        }
    }

    // Returns whether `f` returned; any panic but an intended one is an
    // error.
    fn catching(&self, f: impl FnOnce()) -> bool {
        let Err(panic) = catch_unwind(AssertUnwindSafe(f)) else {
            return true;
        };
        let message = panic
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()))
            .unwrap_or_default();
        if !message.starts_with("intended") {
            self.error(format!("unexpected panic: {message}"));
        }
        false
    }

    // Polls until a poll completes without a panic.
    fn drain(&self) {
        for _ in 0..32 {
            if self.catching(Executor::poll_local) {
                if !self.paused.get() {
                    for (i, effect) in self.effects.borrow().iter().enumerate()
                    {
                        if effect.runs.get() == 0
                            && !effect.disposed.get()
                            && !effect.panicked.get()
                        {
                            self.error(format!(
                                "effect {i} did not run in the tick it was \
                                 created in"
                            ));
                        }
                    }
                }
                return;
            }
        }
        self.error("every poll panicked".into());
    }

    fn step(self: &Rc<Self>, step: Step, tasks: Option<&Tasks>) {
        match step {
            Step::Create(owner, spec) => {
                self.owners[owner].with(|| self.create(spec))
            }
            Step::Write(signal) => self.write(signal),
            Step::WritePanic(signal) => self.signals[signal].set(PANIC),
            Step::Cleanup(owner) => self.owners[owner].cleanup(),
            Step::Poll => self.drain(),
            Step::PollOne => {
                if let Some(tasks) = tasks {
                    self.catching(|| _ = tasks.poll_one());
                }
            }
        }
    }

    fn finish(&self) {
        // A pause during a round leaves effects behind, so the last round
        // is one without pauses. Each effect pauses at most once.
        for _ in 0..=MAX_EFFECTS {
            for owner in &self.owners {
                owner.resume();
            }
            let effects = self.effects.borrow().clone();
            for effect in &effects {
                let owner = effect.owner.borrow().clone();
                if let Some(owner) = owner.and_then(|owner| owner.upgrade()) {
                    owner.resume();
                }
            }
            let pauses = self.pauses.get();
            self.write(0);
            self.write(1);
            self.drain();
            if self.pauses.get() == pauses {
                break;
            }
        }
        let effects = self.effects.borrow().clone();
        // cleanups and second runs may have written after these writes
        let last = (
            self.signals[0].get_untracked(),
            self.signals[1].get_untracked(),
        );
        for (i, effect) in effects.iter().enumerate() {
            if effect.runs.get() > 0
                && !effect.disposed.get()
                && !effect.panicked.get()
                && effect.seen.get() != last
            {
                self.error(format!(
                    "effect {i} missed the last write: saw {:?}",
                    effect.seen.get()
                ));
            }
        }
        self.closing.set(true);
        for owner in self.owners.iter().rev() {
            owner.cleanup();
        }
        self.catching(Executor::poll_local);
    }
}

fn dispose(record: &Record) {
    record.disposed.set(true);
    if let Some(handle) = record.handle.get() {
        handle.dispose();
    }
}

fn run_world(
    steps: Vec<Step>,
    tasks: Option<&Tasks>,
) -> Result<(), TestCaseError> {
    let world = World::new();
    for step in steps {
        world.step(step, tasks);
    }
    world.finish();
    let errors = world.errors.borrow();
    prop_assert!(errors.is_empty(), "{errors:#?}");
    Ok(())
}

#[derive(Clone, Copy)]
struct Mix {
    pause: bool,
    panics: bool,
    poll_one: bool,
}

fn act(mix: Mix) -> BoxedStrategy<Act> {
    let mut acts = vec![
        prop_oneof![Just(Place::Root), Just(Place::Beside), Just(Place::Below)]
            .prop_map(Act::Create)
            .boxed(),
        Just(Act::DisposeSelf).boxed(),
        (0..8usize).prop_map(Act::Dispose).boxed(),
        (1..4usize).prop_map(Act::CleanupOwner).boxed(),
        (0..8usize).prop_map(Act::CleanupEffectOwner).boxed(),
        (0..2usize).prop_map(Act::Write).boxed(),
    ];
    if mix.pause {
        acts.push((0..4usize).prop_map(Act::Pause).boxed());
        acts.push((0..4usize).prop_map(Act::Resume).boxed());
    }
    proptest::strategy::Union::new(acts).boxed()
}

fn spec(mix: Mix) -> impl Strategy<Value = Spec> {
    let cleanup = prop_oneof![
        Just(CleanupAct::Create),
        (0..2usize).prop_map(CleanupAct::Write)
    ];
    (
        any::<bool>(),
        proptest::option::of((1..=2u32, act(mix))),
        proptest::option::of(cleanup),
        any::<bool>(),
    )
        .prop_map(move |(reads_memo, act, on_cleanup, panics)| Spec {
            reads_memo,
            act,
            on_cleanup,
            panics: mix.panics && panics,
        })
}

fn steps(mix: Mix) -> impl Strategy<Value = Vec<Step>> {
    let create = (0..4usize, spec(mix))
        .prop_map(|(owner, spec)| Step::Create(owner, spec))
        .boxed();
    let mut steps = vec![
        (3, create.clone()),
        (2, (0..2usize).prop_map(Step::Write).boxed()),
        (1, (1..4usize).prop_map(Step::Cleanup).boxed()),
        (2, Just(Step::Poll).boxed()),
    ];
    if mix.panics {
        steps.push((1, (0..2usize).prop_map(Step::WritePanic).boxed()));
    }
    if mix.poll_one {
        steps.push((3, Just(Step::PollOne).boxed()));
    }
    (
        proptest::collection::vec(create, 1..=4),
        proptest::collection::vec(
            proptest::strategy::Union::new_weighted(steps),
            0..=12,
        ),
    )
        .prop_map(|(mut first, rest)| {
            first.push(Step::Poll);
            first.extend(rest);
            first
        })
}

fn quiet_intended_panics() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let default = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let payload = info.payload();
            let message = payload
                .downcast_ref::<String>()
                .map(String::as_str)
                .or_else(|| payload.downcast_ref::<&str>().copied());
            if !message.is_some_and(|m| m.starts_with("intended")) {
                default(info);
            }
        }));
    });
}

fn check_world(mix: Mix, tasks: Option<&Tasks>) {
    quiet_intended_panics();
    let mut runner = TestRunner::new(Config {
        cases: 128,
        failure_persistence: None,
        ..Config::default()
    });
    match runner.run(&steps(mix), |steps| run_world(steps, tasks)) {
        Ok(()) => {}
        Err(TestError::Fail(reason, steps)) => {
            panic!("{reason}\nminimal case: {steps:#?}")
        }
        Err(e) => panic!("{e}"),
    }
}

#[test]
fn effects_create_dispose_and_write_while_running() {
    _ = Executor::init_futures_executor();
    check_world(
        Mix {
            pause: false,
            panics: false,
            poll_one: false,
        },
        None,
    );
}

#[test]
fn effects_pause_and_resume_owners_while_running() {
    _ = Executor::init_futures_executor();
    check_world(
        Mix {
            pause: true,
            panics: false,
            poll_one: false,
        },
        None,
    );
}

#[test]
fn panicking_effects_and_memos_leave_the_rest_running() {
    _ = Executor::init_futures_executor();
    check_world(
        Mix {
            pause: false,
            panics: true,
            poll_one: false,
        },
        None,
    );
}

#[test]
fn one_task_at_a_time_oldest_first() {
    on_stepper(Order::Fifo, |tasks| {
        check_world(
            Mix {
                pause: false,
                panics: true,
                poll_one: true,
            },
            Some(tasks),
        )
    });
}

#[test]
fn one_task_at_a_time_newest_first() {
    on_stepper(Order::NewestFirst, |tasks| {
        check_world(
            Mix {
                pause: false,
                panics: true,
                poll_one: true,
            },
            Some(tasks),
        )
    });
}

// A render effect whose initial value is still pending: writes may come
// before it resolves, and the effect or its owner may go away at any point.
// Once resolved and live, it has seen the latest write after each poll;
// once gone, it never runs again.

#[derive(Debug, Clone, Copy)]
enum Pending {
    Write,
    Resolve,
    Poll,
    Drop,
    CleanupOwner,
}

fn run_pending(
    (reads_while_pending, steps): (bool, Vec<Pending>),
) -> Result<(), TestCaseError> {
    let root = Owner::new();
    root.set();
    let _clean_up = CleanUp(root.clone());
    let owner = root.child();
    let signal = ArcRwSignal::new(0u32);
    let gone = Rc::new(Cell::new(false));
    let late = Rc::new(Cell::new(0));
    let seen = Rc::new(Cell::new(None::<u32>));
    let slot = Rc::new(RefCell::new(None::<RenderEffect<u32>>));
    let (resolve, resolved) = oneshot::channel::<()>();
    let mut resolve = Some(resolve);

    let (build, abort) = abortable({
        let signal = signal.clone();
        let (gone, late, seen, slot) =
            (gone.clone(), late.clone(), seen.clone(), slot.clone());
        async move {
            let effect = RenderEffect::new_with_async_value(
                {
                    let signal = signal.clone();
                    let (gone, seen) = (gone.clone(), seen.clone());
                    move |_| {
                        if gone.get() {
                            late.set(late.get() + 1);
                        }
                        let value = signal.get();
                        seen.set(Some(value));
                        value
                    }
                },
                // either from before it was pending, or once it resolves
                async move {
                    let before = reads_while_pending.then(|| signal.get());
                    _ = resolved.await;
                    let value = before.unwrap_or_else(|| signal.get());
                    seen.set(Some(value));
                    value
                },
            )
            .await;
            if !gone.get() {
                *slot.borrow_mut() = Some(effect);
            }
        }
    });
    Executor::spawn_local(async move {
        _ = build.await;
    });
    let drop_effect = SendWrapper::new({
        let (gone, slot) = (gone.clone(), slot.clone());
        move || {
            gone.set(true);
            abort.abort();
            slot.borrow_mut().take();
        }
    });
    // it's not redundant, it's due to the SendWrapper deref
    #[allow(clippy::redundant_closure)]
    owner.with(|| on_cleanup(move || drop_effect()));

    let mut written = 0;
    let poll = |written: u32| -> Result<(), TestCaseError> {
        Executor::poll_local();
        if slot.borrow().is_some() {
            prop_assert_eq!(seen.get(), Some(written), "missed a write");
        }
        Ok(())
    };
    for step in steps {
        match step {
            Pending::Write => {
                written += 1;
                signal.set(written);
            }
            Pending::Resolve => {
                if let Some(resolve) = resolve.take() {
                    _ = resolve.send(());
                }
            }
            Pending::Poll => poll(written)?,
            // As a view does, the effect lives as long as its owner.
            Pending::Drop | Pending::CleanupOwner => owner.cleanup(),
        }
    }
    if let Some(resolve) = resolve.take() {
        _ = resolve.send(());
    }
    poll(written)?;
    written += 1;
    signal.set(written);
    poll(written)?;
    prop_assert_eq!(late.get(), 0, "ran after it was dropped");
    prop_assert_eq!(slot.borrow().is_some(), !gone.get());
    Ok(())
}

#[test]
fn render_effect_with_pending_initial_value() {
    _ = Executor::init_futures_executor();
    let steps = proptest::collection::vec(
        prop_oneof![
            3 => Just(Pending::Write),
            2 => Just(Pending::Resolve),
            3 => Just(Pending::Poll),
            1 => Just(Pending::Drop),
            1 => Just(Pending::CleanupOwner),
        ],
        0..=10,
    );
    let mut runner = TestRunner::new(Config {
        cases: 256,
        failure_persistence: None,
        ..Config::default()
    });
    match runner.run(&(any::<bool>(), steps), run_pending) {
        Ok(()) => {}
        Err(TestError::Fail(reason, case)) => {
            panic!("{reason}\nminimal case: {case:#?}")
        }
        Err(e) => panic!("{e}"),
    }
}
