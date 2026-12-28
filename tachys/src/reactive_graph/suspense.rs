use crate::{
    html::attribute::{Attribute, any_attribute::AnyAttribute},
    hydration::Cursor,
    ssr::StreamBuilder,
    view::{
        Mountable, Position, PositionState, Render, RenderFlags, RenderHtml,
        add_attr::AddAnyAttr, iterators::OptionState,
    },
};
use any_spawner::Executor;
use futures::{
    FutureExt,
    future::{AbortHandle, Abortable},
    select,
};
use or_poisoned::OrPoisoned;
use reactive_graph::{
    computed::{
        ScopedFuture,
        suspense::{LocalResourceNotifier, SuspenseContext},
    },
    graph::{
        AnySource, AnySubscriber, Observer, ReactiveNode, Source, Subscriber,
        ToAnySubscriber, WithObserver,
    },
    owner::{PreviousRun, on_cleanup, provide_context, use_context},
};
use std::{
    cell::RefCell,
    fmt::Debug,
    future::{Future, IntoFuture, ready},
    mem,
    pin::Pin,
    rc::Rc,
    sync::{Arc, Mutex, Weak},
};
use throw_error::ErrorHook;

/// A suspended `Future`, which can be used in the view.
pub struct Suspend<T> {
    pub(crate) subscriber: SuspendSubscriber,
    pub(crate) inner: Pin<Box<dyn Future<Output = T> + Send>>,
    // whether this replaces the current view at once, see `Suspend::resolved`
    is_resolved: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct SuspendSubscriber {
    inner: Arc<SuspendSubscriberInner>,
}

#[derive(Debug)]
struct SuspendSubscriberInner {
    outer_subscriber: Option<AnySubscriber>,
    sources: Mutex<Vec<AnySource>>,
}

impl SuspendSubscriber {
    pub fn new() -> Self {
        let outer_subscriber = Observer::get();
        Self {
            inner: Arc::new(SuspendSubscriberInner {
                outer_subscriber,
                sources: Default::default(),
            }),
        }
    }

    /// Re-links all reactive sources from this to another subscriber.
    ///
    /// This is used to collect reactive dependencies during the rendering phase, and only later
    /// connect them to any outer effect, to prevent the completion of async resources from
    /// triggering the render effect to run a second time.
    pub fn forward(&self) {
        if let Some(to) = &self.inner.outer_subscriber {
            self.forward_to(to);
        }
    }

    fn forward_to(&self, to: &AnySubscriber) {
        let sources = self.inner.sources.lock().or_poisoned().clone();
        for source in sources {
            source.add_subscriber(to.clone());
            to.add_source(source);
        }
    }
}

impl ReactiveNode for SuspendSubscriberInner {
    fn mark_dirty(&self) {}

    fn mark_check(&self) {}

    fn mark_subscribers_check(&self) {}

    fn update_if_necessary(&self) -> bool {
        false
    }
}

impl Subscriber for SuspendSubscriberInner {
    fn add_source(&self, source: AnySource) {
        self.sources.lock().or_poisoned().push(source);
    }

    fn clear_sources(&self, subscriber: &AnySubscriber) {
        for source in mem::take(&mut *self.sources.lock().or_poisoned()) {
            source.remove_subscriber(subscriber);
        }
    }
}

impl ToAnySubscriber for SuspendSubscriber {
    fn to_any_subscriber(&self) -> AnySubscriber {
        AnySubscriber(
            Arc::as_ptr(&self.inner) as usize,
            Arc::downgrade(&self.inner) as Weak<dyn Subscriber + Send + Sync>,
        )
    }
}

impl<T> Suspend<T> {
    /// Creates a new suspended view.
    pub fn new<Fut>(fut: Fut) -> Self
    where
        Fut: IntoFuture<Output = T>,
        Fut::IntoFuture: Send + 'static,
    {
        let subscriber = SuspendSubscriber::new();
        let any_subscriber = subscriber.to_any_subscriber();
        let inner = any_subscriber
            .with_observer(|| Box::pin(ScopedFuture::new(fut.into_future())));
        Self {
            subscriber,
            inner,
            is_resolved: false,
        }
    }

    /// Waits for the view ahead of rendering it. This also subscribes the observer in which the
    /// `Suspend` was created to what its future has read.
    #[doc(hidden)]
    pub async fn resolve_ahead(self) -> ResolvedSuspend<T> {
        let view = self.inner.await;
        self.subscriber.forward();
        ResolvedSuspend {
            view,
            reads: self.subscriber,
        }
    }

    /// Creates a view that has already been resolved. It replaces the current view at once, while
    /// a `Future` that happens to be ready only does so after a tick.
    #[doc(hidden)]
    pub fn resolved(view: T) -> Self
    where
        T: Send + 'static,
    {
        Self {
            is_resolved: true,
            ..Self::new(ready(view))
        }
    }
}

/// A view that has been resolved with [`Suspend::resolve_ahead`].
#[doc(hidden)]
pub struct ResolvedSuspend<T> {
    view: T,
    reads: SuspendSubscriber,
}

impl<T> ResolvedSuspend<T> {
    /// The view, to render it. This subscribes the current observer to what resolving it read.
    pub fn into_inner(self) -> T {
        if let Some(observer) = Observer::get() {
            self.reads.forward_to(&observer);
        }
        self.view
    }
}

impl<T> Debug for Suspend<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Suspend").finish()
    }
}

/// Retained view state for [`Suspend`].
pub struct SuspendState<T>
where
    T: Render,
{
    inner: Rc<RefCell<OptionState<T>>>,
    previous_run: Rc<RefCell<Option<PreviousRun>>>,
}

impl<T> SuspendState<T>
where
    T: Render,
{
    fn replace(&self, view: T) {
        // a nested `Suspend` that is rebuilt here can keep the previous view's
        // values alive until it resolves in turn
        let rebuild = || Some(view).rebuild(&mut *self.inner.borrow_mut());
        match self.previous_run.take() {
            Some(previous_run) => previous_run.replace_with(rebuild),
            None => rebuild(),
        }
    }
}

impl<T> Mountable for SuspendState<T>
where
    T: Render,
{
    fn unmount(&mut self) {
        self.inner.borrow_mut().unmount();
    }

    fn mount(
        &mut self,
        parent: &crate::renderer::types::Element,
        marker: Option<&crate::renderer::types::Node>,
    ) {
        self.inner.borrow_mut().mount(parent, marker);
    }

    fn insert_before_this(&self, child: &mut dyn Mountable) -> bool {
        self.inner.borrow_mut().insert_before_this(child)
    }

    fn elements(&self) -> Vec<crate::renderer::types::Element> {
        self.inner.borrow().elements()
    }
}

impl<T> Render for Suspend<T>
where
    T: Render + 'static,
{
    type State = SuspendState<T>;

    fn build(self) -> Self::State {
        let Self {
            subscriber, inner, ..
        } = self;

        // create a Future that will be aborted on on_cleanup
        // this prevents trying to access signals or other resources inside the Suspend, after the
        // await, if they have already been cleaned up
        let (abort_handle, abort_registration) = AbortHandle::new_pair();
        let mut fut = Box::pin(Abortable::new(inner, abort_registration));
        on_cleanup(move || abort_handle.abort());

        // poll the future once immediately
        // if it's already available, start in the ready state
        // otherwise, start with the fallback
        let initial = fut.as_mut().now_or_never().and_then(Result::ok);
        let initially_pending = initial.is_none();
        let inner = Rc::new(RefCell::new(initial.build()));

        // get a unique ID if there's a SuspenseContext
        let id = use_context::<SuspenseContext>().map(|sc| sc.task_id());
        let error_hook = use_context::<Arc<dyn ErrorHook>>();

        // if the initial state was pending, spawn a future to wait for it
        // spawning immediately means that our now_or_never poll result isn't lost
        // if it wasn't pending at first, we don't need to poll the Future again
        if initially_pending {
            reactive_graph::spawn_local_scoped({
                let state = Rc::clone(&inner);
                async move {
                    let _guard = error_hook.as_ref().map(|hook| {
                        throw_error::set_error_hook(Arc::clone(hook))
                    });

                    let value = fut.as_mut().await;
                    drop(id);

                    if let Ok(value) = value {
                        Some(value).rebuild(&mut *state.borrow_mut());
                    }

                    subscriber.forward();
                }
            });
        } else {
            subscriber.forward();
        }

        SuspendState {
            inner,
            previous_run: Default::default(),
        }
    }

    fn rebuild(self, state: &mut Self::State) {
        let Self {
            subscriber,
            mut inner,
            is_resolved,
        } = self;

        let error_hook = use_context::<Arc<dyn ErrorHook>>();

        if is_resolved && let Some(view) = inner.as_mut().now_or_never() {
            let _guard = error_hook.map(throw_error::set_error_hook);
            state.replace(view);
            subscriber.forward();
            return;
        }

        // create a Future that will be aborted on on_cleanup
        // this prevents trying to access signals or other resources inside the Suspend, after the
        // await, if they have already been cleaned up
        let (abort_handle, abort_registration) = AbortHandle::new_pair();
        let fut = Abortable::new(inner, abort_registration);
        let cleaned_up = abort_handle.clone();
        on_cleanup(move || abort_handle.abort());

        // get a unique ID if there's a SuspenseContext
        let id = use_context::<SuspenseContext>().map(|sc| sc.task_id());

        // the current view stays mounted until the future resolves: keep what was created
        // alongside it alive until then. if an earlier rebuild is still pending, the current
        // view is the one from before that rebuild, which is already being kept.
        if state.previous_run.borrow().is_none() {
            *state.previous_run.borrow_mut() = PreviousRun::keep();
        }

        // spawn the future, and rebuild the state when it resolves
        reactive_graph::spawn_local_scoped({
            let state = SuspendState {
                inner: Rc::clone(&state.inner),
                previous_run: Rc::clone(&state.previous_run),
            };
            async move {
                let _guard = error_hook
                    .as_ref()
                    .map(|hook| throw_error::set_error_hook(Arc::clone(hook)));

                let value = fut.await;
                drop(id);

                // waiting a tick here allows Suspense to remount if necessary, which prevents some
                // edge cases in which a rebuild can't happen while unmounted because the DOM node
                // has no parent
                Executor::tick().await;
                // this may have been cleaned up while it waited for the tick
                if let Ok(value) = value
                    && !cleaned_up.is_aborted()
                {
                    state.replace(value);
                }

                subscriber.forward();
            }
        });
    }
}

impl<T> AddAnyAttr for Suspend<T>
where
    T: Send + AddAnyAttr + 'static,
{
    type Output<SomeNewAttr: Attribute> =
        Suspend<<T as AddAnyAttr>::Output<SomeNewAttr::CloneableOwned>>;

    fn add_any_attr<NewAttr: Attribute>(
        self,
        attr: NewAttr,
    ) -> Self::Output<NewAttr>
    where
        Self::Output<NewAttr>: RenderHtml,
    {
        let attr = attr.into_cloneable_owned();
        Suspend::new(async move {
            let this = self.inner.await;
            this.add_any_attr(attr)
        })
    }
}

impl<T> RenderHtml for Suspend<T>
where
    T: RenderHtml + Sized + 'static,
{
    type AsyncOutput = Option<T>;
    type Owned = Self;

    const MIN_LENGTH: usize = T::MIN_LENGTH;

    fn to_html_with_buf(
        self,
        buf: &mut String,
        position: &mut Position,
        flags: RenderFlags,
        extra_attrs: Vec<AnyAttribute>,
    ) {
        // TODO wrap this with a Suspense as needed
        // currently this is just used for Routes, which creates a Suspend but never actually needs
        // it (because we don't lazy-load routes on the server)
        if let Some(inner) = self.inner.now_or_never() {
            inner.to_html_with_buf(buf, position, flags, extra_attrs);
        }
    }

    fn to_html_async_with_buf<const OUT_OF_ORDER: bool>(
        self,
        buf: &mut StreamBuilder,
        position: &mut Position,
        flags: RenderFlags,
        extra_attrs: Vec<AnyAttribute>,
    ) where
        Self: Sized,
    {
        let mut fut = Box::pin(self.inner);
        match fut.as_mut().now_or_never() {
            Some(inner) => inner.to_html_async_with_buf::<OUT_OF_ORDER>(
                buf,
                position,
                flags,
                extra_attrs,
            ),
            None => {
                if use_context::<SuspenseContext>().is_none() {
                    buf.next_id();
                    let (local_tx, mut local_rx) =
                        futures::channel::oneshot::channel::<()>();
                    provide_context(LocalResourceNotifier::from(local_tx));
                    let mut fut = fut.fuse();
                    let fut = async move {
                        select! {
                            _  = local_rx => None,
                            value = fut => Some(value)
                        }
                    };
                    let id = buf.clone_id();

                    // out-of-order streams immediately push fallback,
                    // wrapped by suspense markers
                    if OUT_OF_ORDER {
                        let mut fallback_position = *position;
                        buf.push_fallback::<()>(
                            (),
                            &mut fallback_position,
                            flags.mark_branches,
                            extra_attrs.clone(),
                        );

                        // TODO in 0.8: this should include a nonce
                        // we do have access to nonces via context (because this is the `reactive_graph` module)
                        // but unfortunately the Nonce type is defined in `leptos`, not in `tachys`
                        //
                        // missing it here only affects top-level Suspend, not Suspense components
                        buf.push_async_out_of_order(
                            fut,
                            position,
                            flags.mark_branches,
                            extra_attrs,
                        );
                    } else {
                        buf.push_async({
                            let mut position = *position;
                            async move {
                                let value = fut.await;
                                let mut builder = StreamBuilder::new(id);
                                value.to_html_async_with_buf::<OUT_OF_ORDER>(
                                    &mut builder,
                                    &mut position,
                                    flags,
                                    extra_attrs,
                                );
                                builder.finish().take_chunks()
                            }
                        });
                        *position = Position::NextChild;
                    }
                }
            }
        }
    }

    // TODO cancellation
    fn hydrate<const FROM_SERVER: bool>(
        self,
        cursor: &Cursor,
        position: &PositionState,
    ) -> Self::State {
        let Self {
            subscriber, inner, ..
        } = self;

        // create a Future that will be aborted on on_cleanup
        // this prevents trying to access signals or other resources inside the Suspend, after the
        // await, if they have already been cleaned up
        let (abort_handle, abort_registration) = AbortHandle::new_pair();
        let mut fut = Box::pin(Abortable::new(inner, abort_registration));
        on_cleanup(move || abort_handle.abort());

        // poll the future once immediately
        // if it's already available, start in the ready state
        // otherwise, start with the fallback
        let initial = fut.as_mut().now_or_never().and_then(Result::ok);
        let initially_pending = initial.is_none();
        let inner = Rc::new(RefCell::new(
            initial.hydrate::<FROM_SERVER>(cursor, position),
        ));

        // get a unique ID if there's a SuspenseContext
        let id = use_context::<SuspenseContext>().map(|sc| sc.task_id());
        let error_hook = use_context::<Arc<dyn ErrorHook>>();

        // if the initial state was pending, spawn a future to wait for it
        // spawning immediately means that our now_or_never poll result isn't lost
        // if it wasn't pending at first, we don't need to poll the Future again
        if initially_pending {
            reactive_graph::spawn_local_scoped({
                let state = Rc::clone(&inner);
                async move {
                    let _guard = error_hook.as_ref().map(|hook| {
                        throw_error::set_error_hook(Arc::clone(hook))
                    });

                    let value = fut.as_mut().await;
                    drop(id);

                    if let Ok(value) = value {
                        Some(value).rebuild(&mut *state.borrow_mut());
                    }

                    subscriber.forward();
                }
            });
        } else {
            subscriber.forward();
        }

        SuspendState {
            inner,
            previous_run: Default::default(),
        }
    }

    async fn hydrate_async(
        self,
        cursor: &Cursor,
        position: &PositionState,
    ) -> Self::State {
        let Self {
            subscriber, inner, ..
        } = self;

        // create a Future that will be aborted on on_cleanup
        // this prevents trying to access signals or other resources inside the Suspend, after the
        // await, if they have already been cleaned up
        let (abort_handle, abort_registration) = AbortHandle::new_pair();
        let mut fut = std::pin::pin!(Abortable::new(inner, abort_registration));
        on_cleanup(move || abort_handle.abort());

        // poll the future once immediately
        let value = match fut.as_mut().now_or_never().and_then(Result::ok) {
            Some(value) => Some(value),
            None => {
                let id =
                    use_context::<SuspenseContext>().map(|sc| sc.task_id());
                let value = fut.as_mut().await.ok();
                drop(id);
                value
            }
        };

        // if pending, wait so we hydrate the real value against the server's HTML
        let inner =
            Rc::new(RefCell::new(value.hydrate_async(cursor, position).await));
        subscriber.forward();
        SuspendState {
            inner,
            previous_run: Default::default(),
        }
    }

    async fn resolve(self) -> Self::AsyncOutput {
        Some(self.inner.await)
    }

    fn dry_resolve(&mut self) {
        // this is a little crazy, but if a Suspend is immediately available, we end up
        // with a situation where polling it multiple times (here in dry_resolve and then in
        // resolve) causes a runtime panic
        // (see https://github.com/leptos-rs/leptos/issues/3113)
        //
        // at the same time, we do need to dry_resolve Suspend so that we can register synchronous
        // resource reads that happen inside them
        // (see https://github.com/leptos-rs/leptos/issues/2917)
        //
        // fuse()-ing the Future doesn't work, because that will cause the subsequent resolve()
        // simply to be pending forever
        //
        // in this case, though, we can simply... discover that the data are already here, and then
        // stuff them back into a new Future, which can safely be polled after its completion
        if let Some(mut inner) = self.inner.as_mut().now_or_never() {
            inner.dry_resolve();
            self.inner = Box::pin(async move { inner })
                as Pin<Box<dyn Future<Output = T> + Send>>;
        }
    }

    fn into_owned(self) -> Self::Owned {
        self
    }
}
