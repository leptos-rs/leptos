use crate::{
    ChooseView, MatchInterface, MatchNestedRoutes, MatchParams, PathSegment,
    RouteList, RouteListing, RouteMatchId,
    flat_router::MatchedRoute,
    hooks::Matched,
    location::{LocationProvider, Url},
    matching::RouteDefs,
    params::ParamsMap,
    view_transition::start_view_transition,
};
use any_spawner::Executor;
use either_of::{Either, EitherOf3};
use futures::{
    FutureExt,
    channel::oneshot,
    future::{AbortHandle, Abortable, Aborted, Shared, join_all},
};
use leptos::{attr::any_attribute::AnyAttribute, component, oco::Oco};
use or_poisoned::OrPoisoned;
use reactive_graph::{
    computed::{ArcMemo, ScopedFuture},
    graph::{
        AnySource, AnySubscriber, Observer, ReactiveNode, Source, Subscriber,
        WithObserver,
    },
    owner::{Owner, WeakOwner, provide_context, use_context},
    signal::{ArcRwSignal, ArcTrigger},
    traits::{
        Get, GetUntracked, Notify, ReadUntracked, Set, Track, With, Write,
    },
    transition::AsyncTransition,
    wrappers::write::SignalSetter,
};
use send_wrapper::SendWrapper;
use std::{
    borrow::Cow,
    cell::{Cell, RefCell},
    fmt::Debug,
    future::Future,
    iter, mem,
    pin::Pin,
    rc::Rc,
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicUsize, Ordering},
    },
};
use tachys::{
    hydration::Cursor,
    reactive_graph::{OwnedView, Suspend},
    ssr::StreamBuilder,
    view::{
        Mountable, Position, PositionState, Render, RenderFlags, RenderHtml,
        add_attr::AddAnyAttr,
        any_view::{AnyView, IntoAny},
        either::EitherOf3State,
    },
};

pub(crate) struct NestedRoutesView<Loc, Defs, FalFn> {
    pub location: Option<Loc>,
    pub routes: RouteDefs<Defs>,
    pub outer_owner: Owner,
    pub current_url: ArcRwSignal<Url>,
    pub base: Option<Oco<'static, str>>,
    pub fallback: FalFn,
    pub set_is_routing: Option<SignalSetter<bool>>,
    pub transition: bool,
}

/// Retained view state for the nested router.
pub(crate) struct NestedRouteViewState<Fal>
where
    Fal: Render,
{
    path: String,
    current_url: ArcRwSignal<Url>,
    outlets: Vec<RouteContext>,
    // TODO loading fallback
    #[allow(clippy::type_complexity)]
    view: Rc<RefCell<EitherOf3State<(), OwnedView<Fal>, AnyView>>>,
    // held to keep the Owner alive until the router is dropped
    #[allow(unused)]
    outer_owner: Owner,
    // how many navigations have occurred
    navigation: Rc<Cell<u64>>,
    // ends the choice of the view that replaces the fallback
    held_choice: Option<AbortHandle>,
}

impl<Loc, Defs, FalFn, Fal> Render for NestedRoutesView<Loc, Defs, FalFn>
where
    Loc: LocationProvider,
    Defs: MatchNestedRoutes,
    FalFn: FnOnce() -> Fal,
    Fal: Render + 'static,
{
    // TODO support fallback while loading
    type State = NestedRouteViewState<Fal>;

    fn build(self) -> Self::State {
        let NestedRoutesView {
            routes,
            outer_owner,
            current_url,
            fallback,
            base,
            ..
        } = self;

        let mut loaders = Vec::new();
        let mut outlets = Vec::new();
        let url = current_url.read_untracked();
        let path = url.path().to_string();

        // match the route
        let new_match = routes.match_route(url.path());

        // start with an empty view because we'll be loading routes async
        let view = outer_owner.with(|| EitherOf3::A(()).build());
        let view = Rc::new(RefCell::new(view));
        let matched_view = match new_match {
            None => {
                // the fallback may navigate, which writes the URL signal
                drop(url);
                EitherOf3::B(
                    outer_owner.child().with(|| OwnedView::new(fallback())),
                )
            }
            Some(route) => {
                route.build_nested_route(
                    &url,
                    base,
                    &mut loaders,
                    &mut outlets,
                    &outer_owner,
                );
                drop(url);

                EitherOf3::C(top_level_outlet(&outlets, &outer_owner))
            }
        };

        let navigation = Rc::new(Cell::new(0));
        Executor::spawn_local({
            let view = Rc::clone(&view);
            let loaders = mem::take(&mut loaders);
            let navigation = Rc::clone(&navigation);
            // set once an outlet renders the view that its preload installed
            let rendered = outlets
                .iter()
                .map(|outlet| Arc::clone(&outlet.owner))
                .collect::<Vec<_>>();
            outer_owner.with(|| {
                ScopedFuture::new(async move {
                    // notify the outlets whose views have loaded, except those
                    // that a navigation has since replaced, removed or rendered
                    let loaded =
                        join_all(loaders).await.into_iter().zip(rendered);
                    notify_loaded(loaded.filter_map(|(loaded, rendered)| {
                        loaded
                            .ok()
                            .filter(|_| rendered.lock().or_poisoned().is_none())
                    }));
                    // a navigation that started in the meantime has rendered
                    // the outlets it shows (or the fallback) itself
                    if navigation.get() == 0 {
                        matched_view.rebuild(&mut *view.borrow_mut());
                    }
                })
            })
        });

        NestedRouteViewState {
            path,
            current_url,
            outlets,
            view,
            outer_owner,
            navigation,
            held_choice: None,
        }
    }

    fn rebuild(self, state: &mut Self::State) {
        let url_snapshot = self.current_url.get_untracked();

        // if the path is the same, we do not need to re-route
        // we can just update the search query and go about our day
        if url_snapshot.path() == state.path {
            for outlet in &state.outlets {
                outlet.url.set(url_snapshot.to_owned());
            }
            return;
        }

        // since the path didn't match, we'll update the retained path for future diffing
        state.path.clear();
        state.path.push_str(url_snapshot.path());

        let new_match = self.routes.match_route(url_snapshot.path());

        *state.current_url.write_untracked() = url_snapshot;
        let navigation_id = state.navigation.get() + 1;
        state.navigation.set(navigation_id);
        if let Some(held_choice) = state.held_choice.take() {
            held_choice.abort();
        }

        match new_match {
            None => {
                EitherOf3::<(), OwnedView<Fal>, AnyView>::B(
                    self.outer_owner
                        .child()
                        .with(|| OwnedView::new((self.fallback)())),
                )
                .rebuild(&mut state.view.borrow_mut());
                for outlet in &state.outlets {
                    outlet.abort_preload();
                }
                state.outlets.clear();
                // the fallback is shown at once; an earlier navigation that is
                // still loading will not clear it
                if let Some(set_is_routing) = self.set_is_routing {
                    set_is_routing.set(false);
                }
                if let Some(loc) = self.location {
                    loc.ready_to_complete();
                }
            }
            Some(route) => {
                if let Some(set_is_routing) = self.set_is_routing {
                    set_is_routing.set(true);
                }

                let mut preloaders = Vec::new();
                let mut full_loaders: Vec<FullLoader> = Vec::new();
                // the fallback (or the first load, if it is still pending)
                // stays on screen until the new view has been chosen
                let top_level_shown =
                    matches!(state.view.borrow().state, EitherOf3::C(_));
                let hold = !top_level_shown && self.set_is_routing.is_some();
                let different_level = route.rebuild_nested_route(
                    &self.current_url.read_untracked(),
                    self.base,
                    &mut 0,
                    &mut preloaders,
                    &mut full_loaders,
                    &mut state.outlets,
                    self.set_is_routing.is_some(),
                    0,
                    &self.outer_owner,
                );

                let location = self.location.clone();
                let is_back = location
                    .as_ref()
                    .map(|nav| nav.is_back().get_untracked())
                    .unwrap_or(false);
                // a navigation that only changes params has no preloads
                let reuses_every_outlet = preloaders.is_empty();
                let held = hold.then(|| {
                    let (held_choice, registration) = AbortHandle::new_pair();
                    state.held_choice = Some(held_choice);
                    let (shown_tx, shown_rx) = oneshot::channel::<()>();
                    full_loaders.push(Box::pin(async move {
                        _ = shown_rx.await;
                        Ok(())
                    }));
                    (
                        state.outlets[0].clone(),
                        Rc::clone(&state.view),
                        Rc::clone(&state.navigation),
                        self.outer_owner.clone(),
                        shown_tx,
                        registration,
                    )
                });
                Executor::spawn_local(async move {
                    let loaded = join_all(preloaders)
                        .await
                        .into_iter()
                        .flatten()
                        .collect::<Vec<_>>();
                    if let Some((
                        outlet,
                        view,
                        navigation,
                        outer_owner,
                        shown,
                        registration,
                    )) = held
                    {
                        let chosen = Abortable::new(
                            {
                                let outlet = outlet.clone();
                                let router = outer_owner.downgrade();
                                async move {
                                    *outlet.ahead.lock().or_poisoned() =
                                        Ahead::Open(Some(router));
                                    outlet.choose_ahead().await;
                                }
                            },
                            registration,
                        );
                        // a later navigation shows its own view instead
                        if chosen.await.is_ok() {
                            let show = move || {
                                // a later navigation may have started while a
                                // view transition waited to show this one
                                if navigation.get() != navigation_id {
                                    return;
                                }
                                EitherOf3::<(), OwnedView<Fal>, AnyView>::C(
                                    top_level_outlet(
                                        std::slice::from_ref(&outlet),
                                        &outer_owner,
                                    ),
                                )
                                .rebuild(&mut *view.borrow_mut());
                                _ = shown.send(());
                            };
                            if self.transition {
                                start_view_transition(
                                    different_level,
                                    is_back,
                                    show,
                                );
                            } else {
                                show();
                            }
                            return;
                        }
                    }
                    // a later navigation may have replaced or removed every
                    // outlet this one loaded, which leaves nothing to show
                    if reuses_every_outlet
                        || loaded
                            .iter()
                            .any(|(_, preload)| !preload.is_aborted())
                    {
                        // tell each one of the outlet triggers that it's ready
                        let notify = move || notify_loaded(loaded);
                        if self.transition {
                            start_view_transition(
                                different_level,
                                is_back,
                                notify,
                            );
                        } else {
                            notify();
                        }
                    }
                });

                let navigation = Rc::clone(&state.navigation);
                Executor::spawn_local(async move {
                    join_all(full_loaders).await;
                    // a later navigation owns is_routing and the location
                    if navigation.get() != navigation_id {
                        return;
                    }
                    if let Some(set_is_routing) = self.set_is_routing {
                        set_is_routing.set(false);
                    }
                    if let Some(loc) = location {
                        loc.ready_to_complete();
                    }
                });

                // if the top-level outlet is not rendered yet (fallback, or
                // the initial load was still pending), show the view instead,
                // unless it is held until the view has been chosen
                if !top_level_shown && !hold {
                    EitherOf3::<(), OwnedView<Fal>, AnyView>::C(
                        top_level_outlet(&state.outlets, &self.outer_owner),
                    )
                    .rebuild(&mut *state.view.borrow_mut());
                }
            }
        }
    }
}

impl<Loc, Defs, Fal, FalFn> AddAnyAttr for NestedRoutesView<Loc, Defs, FalFn>
where
    Loc: LocationProvider + Send,
    Defs: MatchNestedRoutes + Send + 'static,
    FalFn: FnOnce() -> Fal + Send + 'static,
    Fal: RenderHtml + 'static,
{
    type Output<SomeNewAttr: leptos::attr::Attribute> =
        NestedRoutesView<Loc, Defs, FalFn>;

    fn add_any_attr<NewAttr: leptos::attr::Attribute>(
        self,
        _attr: NewAttr,
    ) -> Self::Output<NewAttr>
    where
        Self::Output<NewAttr>: RenderHtml,
    {
        todo!()
    }
}

impl<Loc, Defs, FalFn, Fal> RenderHtml for NestedRoutesView<Loc, Defs, FalFn>
where
    Loc: LocationProvider + Send,
    Defs: MatchNestedRoutes + Send + 'static,
    FalFn: FnOnce() -> Fal + Send + 'static,
    Fal: RenderHtml + 'static,
{
    type AsyncOutput = Self;
    type Owned = Self;

    const MIN_LENGTH: usize = 0; // TODO

    fn dry_resolve(&mut self) {}

    async fn resolve(self) -> Self::AsyncOutput {
        self
    }

    fn to_html_with_buf(
        self,
        buf: &mut String,
        position: &mut Position,
        flags: RenderFlags,
        extra_attrs: Vec<AnyAttribute>,
    ) {
        // if this is being run on the server for the first time, generating all possible routes
        if RouteList::is_generating() {
            // add routes
            let (base, routes) = self.routes.generate_routes();
            let routes = routes
                .into_iter()
                .map(|data| {
                    let path = base
                        .into_iter()
                        .flat_map(|base| {
                            iter::once(PathSegment::Static(
                                base.to_string().into(),
                            ))
                        })
                        .chain(data.segments)
                        .collect::<Vec<_>>();
                    RouteListing::new(
                        path,
                        data.ssr_mode,
                        data.methods,
                        data.regenerate,
                    )
                })
                .collect::<Vec<_>>();

            // add fallback
            // TODO fix: causes overlapping route issues on Axum
            /*routes.push(RouteListing::new(
                [PathSegment::Static(
                    base.unwrap_or_default().to_string().into(),
                )],
                SsrMode::Async,
                [
                    Method::Get,
                    Method::Post,
                    Method::Put,
                    Method::Patch,
                    Method::Delete,
                ],
                None,
            ));*/

            RouteList::register(RouteList::from(routes));
        } else {
            let NestedRoutesView {
                routes,
                outer_owner,
                current_url,
                fallback,
                base,
                ..
            } = self;
            let current_url = current_url.read_untracked();

            let mut outlets = Vec::new();
            let new_match = routes.match_route(current_url.path());
            let view = match new_match {
                None => Either::Left(fallback()),
                Some(route) => {
                    let mut loaders = Vec::new();
                    route.build_nested_route(
                        &current_url,
                        base,
                        &mut loaders,
                        &mut outlets,
                        &outer_owner,
                    );

                    // outlets will not send their views if the loaders are never polled
                    // the loaders are async so that they can lazy-load routes in the browser,
                    // but they should always be synchronously available on the server
                    join_all(mem::take(&mut loaders))
                        .now_or_never()
                        .expect("async routes not supported in SSR");

                    Either::Right(top_level_outlet(&outlets, &outer_owner))
                }
            };
            view.to_html_with_buf(buf, position, flags, extra_attrs);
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
        let NestedRoutesView {
            routes,
            outer_owner,
            current_url,
            fallback,
            base,
            ..
        } = self;
        let current_url = current_url.read_untracked();

        let mut outlets = Vec::new();
        let new_match = routes.match_route(current_url.path());
        let view = match new_match {
            None => Either::Left(fallback()),
            Some(route) => {
                let mut loaders = Vec::new();
                route.build_nested_route(
                    &current_url,
                    base,
                    &mut loaders,
                    &mut outlets,
                    &outer_owner,
                );

                let preload_owners = outlets
                    .iter()
                    .map(|o| o.preload_owner.clone())
                    .collect::<Vec<_>>();
                outer_owner
                    .with(|| Owner::on_cleanup(move || drop(preload_owners)));

                // outlets will not send their views if the loaders are never polled
                // the loaders are async so that they can lazy-load routes in the browser,
                // but they should always be synchronously available on the server
                join_all(mem::take(&mut loaders))
                    .now_or_never()
                    .expect("async routes not supported in SSR");

                Either::Right(top_level_outlet(&outlets, &outer_owner))
            }
        };
        view.to_html_async_with_buf::<OUT_OF_ORDER>(
            buf,
            position,
            flags,
            extra_attrs,
        );
    }

    fn hydrate<const FROM_SERVER: bool>(
        self,
        cursor: &Cursor,
        position: &PositionState,
    ) -> Self::State {
        let NestedRoutesView {
            routes,
            outer_owner,
            current_url,
            fallback,
            base,
            ..
        } = self;

        let mut loaders = Vec::new();
        let mut outlets = Vec::new();
        let url = current_url.read_untracked();
        let path = url.path().to_string();

        // match the route
        let new_match = routes.match_route(url.path());

        // start with an empty view because we'll be loading routes async
        let view = Rc::new(RefCell::new(
            match new_match {
                None => {
                    // the fallback may navigate, which writes the URL signal
                    drop(url);
                    EitherOf3::B(
                        outer_owner.child().with(|| OwnedView::new(fallback())),
                    )
                }
                Some(route) => {
                    route.build_nested_route(
                        &url,
                        base,
                        &mut loaders,
                        &mut outlets,
                        &outer_owner,
                    );
                    drop(url);

                    join_all(mem::take(&mut loaders)).now_or_never().expect(
                        "lazy routes not supported with hydrate_body(); use \
                         hydrate_lazy() instead",
                    );
                    EitherOf3::C(top_level_outlet(&outlets, &outer_owner))
                }
            }
            .hydrate::<FROM_SERVER>(cursor, position),
        ));

        NestedRouteViewState {
            path,
            current_url,
            outlets,
            view,
            outer_owner,
            navigation: Default::default(),
            held_choice: None,
        }
    }

    async fn hydrate_async(
        self,
        cursor: &Cursor,
        position: &PositionState,
    ) -> Self::State {
        let NestedRoutesView {
            routes,
            outer_owner,
            current_url,
            fallback,
            base,
            ..
        } = self;

        let mut loaders = Vec::new();
        let mut outlets = Vec::new();
        let url = current_url.read_untracked();
        let path = url.path().to_string();

        // match the route
        let new_match = routes.match_route(url.path());

        // start with an empty view because we'll be loading routes async
        let view = Rc::new(RefCell::new(
            match new_match {
                None => {
                    // the fallback may navigate, which writes the URL signal
                    drop(url);
                    EitherOf3::B(
                        outer_owner.child().with(|| OwnedView::new(fallback())),
                    )
                }
                Some(route) => {
                    route.build_nested_route(
                        &url,
                        base,
                        &mut loaders,
                        &mut outlets,
                        &outer_owner,
                    );
                    drop(url);

                    join_all(mem::take(&mut loaders)).await;
                    EitherOf3::C(top_level_outlet(&outlets, &outer_owner))
                }
            }
            .hydrate_async(cursor, position)
            .await,
        ));

        NestedRouteViewState {
            path,
            current_url,
            outlets,
            view,
            outer_owner,
            navigation: Default::default(),
            held_choice: None,
        }
    }

    fn into_owned(self) -> Self::Owned {
        self
    }
}

type OutletViewFn = Box<dyn FnMut(Owner) -> ViewFuture + Send>;

type ViewFuture = Pin<Box<dyn Future<Output = AnyView> + Send>>;

pub(crate) struct RouteContext {
    id: RouteMatchId,
    trigger: ArcTrigger,
    url: ArcRwSignal<Url>,
    params: ArcRwSignal<ParamsMap>,
    own_params: ArcRwSignal<ParamsMap>,
    pub matched: ArcRwSignal<String>,
    base: Option<Oco<'static, str>>,
    view_fn: Arc<Mutex<OutletViewFn>>,
    owner: Arc<Mutex<Option<Owner>>>,
    preload_owner: Owner,
    child: ChildRoute,
    preload_abort: Arc<Mutex<Option<AbortHandle>>>,
    full_abort: Arc<Mutex<Option<AbortHandle>>>,
    renderers: Arc<AtomicUsize>,
    chosen: Shared<oneshot::Receiver<()>>,
    ahead: Arc<Mutex<Ahead>>,
}

/// An outlet's view that is chosen before the view around its `<Outlet/>` is
/// shown, so that a navigation that holds the previous page shows both at
/// once.
#[derive(Default)]
enum Ahead {
    #[default]
    Closed,
    /// The view above is being chosen: the `<Outlet/>` that it creates leaves
    /// its owner here.
    Open(Option<WeakOwner>),
    /// Ends the choice, when a navigation installs another view.
    Choosing(AbortHandle),
    /// The view, until the `<Outlet/>` with this owner renders it.
    Chosen(WeakOwner, AnyView, Arc<ReadSources>),
}

#[derive(Clone)]
pub(crate) struct ChildRoute(Arc<Mutex<Option<RouteContext>>>);

impl Debug for RouteContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RouteContext")
            .field("id", &self.id)
            .field("trigger", &self.trigger)
            .field("url", &self.url)
            .field("params", &self.params)
            .field("matched", &self.matched)
            .field("base", &self.base)
            .finish_non_exhaustive()
    }
}

impl RouteContext {
    /// Cancels the preload of the view most recently scheduled for this
    /// outlet.
    fn abort_preload(&self) {
        if let Some(handle) = self.preload_abort.lock().or_poisoned().take() {
            handle.abort();
        }
    }

    /// Makes `preloader` the preload of this outlet's view, cancelling the
    /// previous one.
    fn preload(
        &self,
        preloader: impl Future<Output = ArcTrigger> + 'static,
    ) -> Preloader {
        let (handle, registration) = AbortHandle::new_pair();
        if let Some(previous) = self
            .preload_abort
            .lock()
            .or_poisoned()
            .replace(handle.clone())
        {
            previous.abort();
        }
        Box::pin(
            Abortable::new(preloader, registration)
                .map(move |loaded| loaded.map(|trigger| (trigger, handle))),
        )
    }

    /// Counts an `<Outlet/>` that renders this outlet, until the returned
    /// guard is dropped.
    fn track_outlet(&self) -> RenderedOutlet {
        self.renderers.fetch_add(1, Ordering::Relaxed);
        RenderedOutlet(self.clone())
    }

    /// Lets the `<Outlet/>` created in `owner` have its view chosen ahead, if
    /// the view around it is being chosen.
    fn choose_ahead_in(&self, owner: &Owner) {
        let mut ahead = self.ahead.lock().or_poisoned();
        if matches!(*ahead, Ahead::Open(None)) {
            *ahead = Ahead::Open(Some(owner.downgrade()));
        }
    }

    /// Takes the view chosen ahead for the `<Outlet/>` created in `owner`, as a
    /// `Suspend` that has resolved, and subscribes the current observer to what
    /// choosing it read.
    fn take_ahead(&self, owner: &Owner) -> Option<Suspend<AnyView>> {
        let mut ahead = self.ahead.lock().or_poisoned();
        match mem::take(&mut *ahead) {
            Ahead::Chosen(outlet, view, sources)
                if outlet.upgrade().as_ref() == Some(owner) =>
            {
                sources.forward();
                Some(Suspend::new(async move { view }))
            }
            other => {
                *ahead = other;
                None
            }
        }
    }

    /// Drops the view chosen ahead, which a navigation has replaced.
    fn cancel_ahead(&self) {
        let mut ahead = self.ahead.lock().or_poisoned();
        match &*ahead {
            Ahead::Choosing(choosing) => {
                choosing.abort();
                *ahead = Ahead::Closed;
            }
            Ahead::Chosen(..) => *ahead = Ahead::Closed,
            Ahead::Closed | Ahead::Open(_) => {}
        }
    }

    /// Ends the waits for this outlet's view and the views below it.
    fn abort_full(&self) {
        if let Some(handle) = self.full_abort.lock().or_poisoned().take() {
            handle.abort();
        }
        let child = self.child.0.lock().or_poisoned().clone();
        if let Some(child) = child {
            child.abort_full();
        }
    }
}

/// An outlet that an `<Outlet/>` renders, counted until this is dropped.
struct RenderedOutlet(RouteContext);

impl Drop for RenderedOutlet {
    fn drop(&mut self) {
        if self.0.renderers.fetch_sub(1, Ordering::Relaxed) == 1 {
            self.0.abort_full();
        }
    }
}

impl Clone for RouteContext {
    fn clone(&self) -> Self {
        Self {
            url: self.url.clone(),
            id: self.id,
            trigger: self.trigger.clone(),
            params: self.params.clone(),
            own_params: self.own_params.clone(),
            matched: self.matched.clone(),
            base: self.base.clone(),
            view_fn: Arc::clone(&self.view_fn),
            owner: Arc::clone(&self.owner),
            child: self.child.clone(),
            preload_owner: self.preload_owner.clone(),
            preload_abort: Arc::clone(&self.preload_abort),
            full_abort: Arc::clone(&self.full_abort),
            renderers: Arc::clone(&self.renderers),
            chosen: self.chosen.clone(),
            ahead: Arc::clone(&self.ahead),
        }
    }
}

impl ChildRoute {
    /// Lets the `<Outlet/>` that the view about to be chosen creates have its
    /// view chosen ahead.
    fn open_ahead(&self) {
        if let Some(child) = &*self.0.lock().or_poisoned() {
            *child.ahead.lock().or_poisoned() = Ahead::Open(None);
        }
    }

    /// Chooses the view of the `<Outlet/>` that a newly chosen view has
    /// created, and the views below it.
    async fn choose_ahead(self) {
        let outlet = self.0.lock().or_poisoned().clone();
        if let Some(outlet) = outlet {
            outlet.choose_ahead().await;
        }
    }
}

impl RouteContext {
    /// Chooses the view of this outlet for the renderer that has left its owner
    /// in `ahead`, and the views below it, each in an async transition.
    fn choose_ahead(self) -> Pin<Box<dyn Future<Output = ()> + Send>> {
        let outlet = self;
        Box::pin(async move {
            let in_outlet = {
                let mut ahead = outlet.ahead.lock().or_poisoned();
                // another choice of the view above may have taken it
                let Ahead::Open(in_outlet) = &mut *ahead else {
                    return;
                };
                let in_outlet = in_outlet.take();
                *ahead = Ahead::Closed;
                in_outlet
            };
            let Some(in_outlet) = in_outlet else { return };
            let Some(owner) = in_outlet.upgrade() else {
                return;
            };
            // a navigation that installs another view for the outlet ends
            // the wait for this one, and the new view is chosen instead
            let (view, sources) = loop {
                let (choosing, registration) = AbortHandle::new_pair();
                *outlet.ahead.lock().or_poisoned() = Ahead::Choosing(choosing);
                outlet.child.open_ahead();
                let sources = Arc::new(ReadSources::default());
                let view =
                    ReadSources::subscriber(&sources).with_observer(|| {
                        ScopedFuture::new(AsyncTransition::run(|| {
                            let mut view_fn =
                                outlet.view_fn.lock().or_poisoned();
                            view_fn(owner.child())
                        }))
                    });
                let below = outlet.child.clone();
                let chosen = Abortable::new(
                    async move {
                        let view = view.await;
                        below.choose_ahead().await;
                        view
                    },
                    registration,
                );
                if let Ok(view) = chosen.await {
                    break (view, sources);
                }
            };
            *outlet.ahead.lock().or_poisoned() =
                Ahead::Chosen(in_outlet, view, sources);
        })
    }
}

/// Collects the reactive sources read while a view is chosen ahead, for the
/// `<Outlet/>` that renders it to subscribe to, as `Suspend` does for a view
/// that it chooses itself.
#[derive(Default)]
struct ReadSources(Mutex<Vec<AnySource>>);

impl ReadSources {
    fn subscriber(this: &Arc<Self>) -> AnySubscriber {
        AnySubscriber(
            Arc::as_ptr(this) as usize,
            Arc::downgrade(this) as Weak<dyn Subscriber + Send + Sync>,
        )
    }

    /// Subscribes the current observer to the sources read.
    fn forward(&self) {
        if let Some(observer) = Observer::get() {
            for source in mem::take(&mut *self.0.lock().or_poisoned()) {
                source.add_subscriber(observer.clone());
                observer.add_source(source);
            }
        }
    }
}

impl ReactiveNode for ReadSources {
    fn mark_dirty(&self) {}

    fn mark_check(&self) {}

    fn mark_subscribers_check(&self) {}

    fn update_if_necessary(&self) -> bool {
        false
    }
}

impl Subscriber for ReadSources {
    fn add_source(&self, source: AnySource) {
        self.0.lock().or_poisoned().push(source);
    }

    fn clear_sources(&self, subscriber: &AnySubscriber) {
        for source in mem::take(&mut *self.0.lock().or_poisoned()) {
            source.remove_subscriber(subscriber);
        }
    }
}

/// Preloads an outlet's view, then installs it and resolves with the trigger
/// that renders it and the handle that cancels it, or with `Err` if it was
/// cancelled while pending (see `RouteContext::preload_abort`).
type Preloader =
    Pin<Box<dyn Future<Output = Result<(ArcTrigger, AbortHandle), Aborted>>>>;

/// Notifies the outlets whose preloads have finished, except those a later
/// navigation has cancelled since.
fn notify_loaded(loaded: impl IntoIterator<Item = (ArcTrigger, AbortHandle)>) {
    for (trigger, preload) in loaded {
        if !preload.is_aborted() {
            trigger.notify();
        }
    }
}

fn own_params<Child: MatchParams>(
    match_params: Vec<(Cow<'static, str>, String)>,
    child: Option<&Child>,
) -> ParamsMap {
    let child_len = child.map_or(0, |child| child.to_params().len());
    let own_len = match_params.len().saturating_sub(child_len);
    match_params.into_iter().take(own_len).collect()
}

/// A navigation's wait for the view of an outlet that it replaces.
type FullLoader = Pin<Box<dyn Future<Output = Result<(), Aborted>>>>;

/// Waits for an outlet's new view, unless no view above renders the outlet.
async fn chosen_if_rendered(
    full_rx: oneshot::Receiver<Option<Owner>>,
    ancestors: Vec<(Shared<oneshot::Receiver<()>>, Arc<AtomicUsize>)>,
) {
    for (chosen, renderers) in ancestors {
        // a view creates its <Outlet/>s while it is being chosen
        _ = chosen.await;
        if renderers.load(Ordering::Relaxed) == 0 {
            return;
        }
    }
    _ = full_rx.await;
}

trait AddNestedRoute {
    fn build_nested_route(
        self,
        url: &Url,
        base: Option<Oco<'static, str>>,
        loaders: &mut Vec<Preloader>,
        outlets: &mut Vec<RouteContext>,
        outer_owner: &Owner,
    );

    #[allow(clippy::too_many_arguments)]
    fn rebuild_nested_route(
        self,
        url: &Url,
        base: Option<Oco<'static, str>>,
        items: &mut usize,
        loaders: &mut Vec<Preloader>,
        full_loaders: &mut Vec<FullLoader>,
        outlets: &mut Vec<RouteContext>,
        set_is_routing: bool,
        level: u8,
        outer_owner: &Owner,
    ) -> u8;
}

impl<Match> AddNestedRoute for Match
where
    Match: MatchInterface + MatchParams,
{
    fn build_nested_route(
        self,
        url: &Url,
        base: Option<Oco<'static, str>>,
        loaders: &mut Vec<Preloader>,
        outlets: &mut Vec<RouteContext>,
        outer_owner: &Owner,
    ) {
        let orig_url = url;

        // the params signal can be updated to allow the same outlet to update to changes in the
        // params, even if there's not a route match change
        let match_params = self.to_params();
        let params = ArcRwSignal::new(match_params.iter().cloned().collect());

        // the URL signal is used for access to things like search query
        // this is provided per nested route, specifically so that navigating *away* from a route
        // does not continuing updating its URL signal, which could do things like triggering
        // resources to run again
        let url = ArcRwSignal::new(url.to_owned());

        // the matched signal will also be updated on every match
        // it's used for relative route resolution
        let matched = ArcRwSignal::new(self.as_matched().to_string());
        let id = self.as_id();
        let (view, child) = self.into_view_and_child();
        let own_params =
            ArcRwSignal::new(own_params(match_params, child.as_ref()));
        let (parent_params, parent_matches): (Vec<_>, Vec<_>) = outlets
            .iter()
            .map(|route| (route.own_params.clone(), route.matched.clone()))
            .unzip();
        let params_including_parents =
            merge_with_parent_params(parent_params, params.clone());
        let matched_including_parents = {
            let matched = matched.clone();
            ArcMemo::new({
                move |_| {
                    parent_matches
                        .iter()
                        .map(|matched| matched.get())
                        .chain(iter::once(matched.get()))
                        .collect::<String>()
                }
            })
        };

        // the trigger and channel will be used to send new boxed AnyViews to the Outlet;
        // whenever we match a different route, the trigger will be triggered and a new view will
        // be sent through the channel to be rendered by the Outlet
        //
        // combining a trigger and a channel allows us to pass ownership of the view;
        // storing a view in a signal would mean we need to keep a copy stored in the signal and
        // require that we can clone it out
        let trigger = ArcTrigger::new();
        // sent by the first view function call to choose the view: an
        // <Outlet/> created again drops its choice
        let (chosen_tx, chosen) = oneshot::channel();
        let chosen_tx = Arc::new(Mutex::new(Some(chosen_tx)));

        // add this outlet to the end of the outlet stack used for diffing
        let outlet = RouteContext {
            id,
            url,
            trigger: trigger.clone(),
            params,
            own_params,
            matched,
            view_fn: Arc::new(Mutex::new(Box::new(|_owner| {
                Box::pin(async { ().into_any() })
            }))),
            base: base.clone(),
            child: ChildRoute(Arc::new(Mutex::new(None))),
            owner: Arc::new(Mutex::new(None)),
            preload_owner: outer_owner.child(),
            preload_abort: Default::default(),
            full_abort: Default::default(),
            renderers: Default::default(),
            chosen: chosen.shared(),
            ahead: Default::default(),
        };
        if !outlets.is_empty() {
            let prev_index = outlets.len().saturating_sub(1);
            *outlets[prev_index].child.0.lock().or_poisoned() =
                Some(outlet.clone());
        }
        outlets.push(outlet.clone());

        // send the initial view through the channel, and recurse through the children
        let preloader = ScopedFuture::new({
            let url = outlet.url.clone();
            let matched = Matched(matched_including_parents);
            let view_fn = Arc::clone(&outlet.view_fn);
            let route_owner = Arc::clone(&outlet.owner);
            let outlet = outlet.clone();
            let params = params_including_parents.clone();
            let url = url.clone();
            let matched = matched.clone();
            async move {
                provide_context(params.clone());
                provide_context(url.clone());
                provide_context(matched.clone());
                outlet
                    .preload_owner
                    .with(|| {
                        provide_context(params.clone());
                        provide_context(url.clone());
                        provide_context(matched.clone());
                        ScopedFuture::new(view.preload())
                    })
                    .await;
                let child = outlet.child.clone();
                let data_owner = outlet.preload_owner.clone();
                *view_fn.lock().or_poisoned() =
                    Box::new(move |owner_where_used| {
                        *route_owner.lock().or_poisoned() =
                            Some(owner_where_used.clone());
                        retain_data_owner(&owner_where_used, &data_owner);
                        let chosen_tx = Arc::clone(&chosen_tx);
                        let view = view.clone();
                        let child = child.clone();
                        let params = params.clone();
                        let url = url.clone();
                        let matched = matched.clone();
                        Box::pin(async move {
                            let view =
                                SendWrapper::new(owner_where_used.with(|| {
                                    provide_context(child);
                                    provide_context(params);
                                    provide_context(url);
                                    provide_context(matched.clone());
                                    ScopedFuture::new(view.choose())
                                }));
                            let view = view.await;
                            if let Some(tx) =
                                chosen_tx.lock().or_poisoned().take()
                            {
                                _ = tx.send(());
                            }
                            let view =
                                MatchedRoute(matched.0.get_untracked(), view);
                            owner_where_used
                                .with(|| OwnedView::new(view).into_any())
                        })
                    });
                trigger
            }
        });
        loaders.push(outlet.preload(preloader));

        // recursively continue building the tree
        // this is important because to build the view, we need access to the outlet
        // and the outlet will be returned from building this child
        if let Some(child) = child {
            child.build_nested_route(
                orig_url,
                base,
                loaders,
                outlets,
                outer_owner,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn rebuild_nested_route(
        self,
        url: &Url,
        base: Option<Oco<'static, str>>,
        items: &mut usize,
        preloaders: &mut Vec<Preloader>,
        full_loaders: &mut Vec<FullLoader>,
        outlets: &mut Vec<RouteContext>,
        set_is_routing: bool,
        level: u8,
        outer_owner: &Owner,
    ) -> u8 {
        let (parent_params, parent_matches): (Vec<_>, Vec<_>) = outlets
            .iter()
            .take(*items)
            .map(|route| (route.own_params.clone(), route.matched.clone()))
            .unzip();

        if outlets.get(*items).is_some() && *items > 0 {
            *outlets[*items - 1].child.0.lock().or_poisoned() =
                Some(outlets[*items].clone());
        }
        let ancestors = outlets
            .iter()
            .zip(outlets.iter().skip(1))
            .take(*items)
            .map(|(parent, outlet)| {
                (parent.chosen.clone(), Arc::clone(&outlet.renderers))
            })
            .collect::<Vec<_>>();

        let current = outlets.get_mut(*items);
        match current {
            // if there's nothing currently in the routes at this point, build from here
            None => {
                self.build_nested_route(
                    url,
                    base,
                    preloaders,
                    outlets,
                    outer_owner,
                );
                level
            }
            Some(current) => {
                // a unique ID for each route, which allows us to compare when we get new matches
                // if two IDs are the same, we do not rerender, but only update the params
                // if the IDs are different, we need to replace the remainder of the tree
                let id = self.as_id();

                // build new params and matched strings
                let match_params = self.to_params();
                let new_params =
                    match_params.iter().cloned().collect::<ParamsMap>();
                let new_match = self.as_matched().to_owned();

                let (view, child) = self.into_view_and_child();
                let new_own_params = own_params(match_params, child.as_ref());

                // if the IDs don't match, everything below in the tree needs to be swapped:
                // 1) replace this outlet with the next view, with a new owner and new signals for
                //    URL/params
                // 2) remove other outlets that are lower down in the match tree
                // 3) build the rest of the list of matched routes, rather than rebuilding,
                //    as all lower outlets needs to be replaced
                if id != current.id {
                    // update the ID of the match at this depth, so that futures rebuilds diff
                    // against the new ID, not the original one
                    current.id = id;

                    // create new URL and params signals
                    let old_url = mem::replace(
                        &mut current.url,
                        ArcRwSignal::new(url.to_owned()),
                    );
                    let old_params = mem::replace(
                        &mut current.params,
                        ArcRwSignal::new(new_params),
                    );
                    let old_own_params = mem::replace(
                        &mut current.own_params,
                        ArcRwSignal::new(new_own_params),
                    );
                    let old_matched = mem::replace(
                        &mut current.matched,
                        ArcRwSignal::new(new_match),
                    );
                    // The replaced preload owner holds the data of the route that is still on
                    // screen until the new view is ready. It is not dropped here or carried into
                    // the preloader (which a later navigation can abort): the displayed view's
                    // owner retains it, see `retain_data_owner`.
                    current.preload_owner = outer_owner.child();
                    let matched_including_parents = {
                        ArcMemo::new({
                            let matched = current.matched.clone();
                            move |_| {
                                parent_matches
                                    .iter()
                                    .map(|matched| matched.get())
                                    .chain(iter::once(matched.get()))
                                    .collect::<String>()
                            }
                        })
                    };
                    let params_including_parents = merge_with_parent_params(
                        parent_params,
                        current.params.clone(),
                    );

                    // sent by the first view function call to choose the
                    // view: an <Outlet/> created again drops its choice
                    let (full_tx, full_rx) = oneshot::channel();
                    let full_tx = Arc::new(Mutex::new(Some(full_tx)));
                    let (chosen_tx, chosen) = oneshot::channel();
                    let chosen_tx = Arc::new(Mutex::new(Some(chosen_tx)));
                    current.chosen = chosen.shared();
                    let (full_abort, registration) = AbortHandle::new_pair();
                    *current.full_abort.lock().or_poisoned() = Some(full_abort);
                    full_loaders.push(Box::pin(Abortable::new(
                        chosen_if_rendered(full_rx, ancestors),
                        registration,
                    )));
                    let outlet = current.clone();

                    // send the new view, with the new owner, through the channel to the Outlet,
                    // and notify the trigger so that the reactive view inside the Outlet tracking
                    // the trigger runs again
                    let preloader = ScopedFuture::new({
                        let trigger = current.trigger.clone();
                        let url = current.url.clone();
                        let matched = Matched(matched_including_parents);
                        let view_fn = Arc::clone(&current.view_fn);
                        let route_owner = Arc::clone(&current.owner);
                        let child = outlet.child.clone();
                        async move {
                            let child = child.clone();
                            outlet
                                .preload_owner
                                .with(|| {
                                    provide_context(
                                        params_including_parents.clone(),
                                    );
                                    provide_context(url.clone());
                                    provide_context(matched.clone());
                                    ScopedFuture::new(async {
                                        if set_is_routing {
                                            AsyncTransition::run(|| {
                                                view.preload()
                                            })
                                            .await;
                                        } else {
                                            view.preload().await;
                                        }
                                    })
                                })
                                .await;
                            let data_owner = outlet.preload_owner.clone();
                            *view_fn.lock().or_poisoned() =
                                Box::new(move |owner_where_used| {
                                    let prev_owner = route_owner
                                        .lock()
                                        .or_poisoned()
                                        .replace(owner_where_used.clone());
                                    retain_data_owner(
                                        &owner_where_used,
                                        &data_owner,
                                    );
                                    let view = view.clone();
                                    let full_tx = Arc::clone(&full_tx);
                                    let chosen_tx = Arc::clone(&chosen_tx);
                                    let child = child.clone();
                                    let params =
                                        params_including_parents.clone();
                                    let url = url.clone();
                                    let matched = matched.clone();
                                    Box::pin(async move {
                                        if set_is_routing {
                                            child.open_ahead();
                                        }
                                        let view = SendWrapper::new(
                                            owner_where_used.with(|| {
                                                provide_context(child.clone());
                                                provide_context(params);
                                                provide_context(url);
                                                provide_context(matched);
                                                ScopedFuture::new(async move {
                                                    if set_is_routing {
                                                        AsyncTransition::run(
                                                            || view.choose(),
                                                        )
                                                        .await
                                                    } else {
                                                        view.choose().await
                                                    }
                                                })
                                            }),
                                        );

                                        let view = view.await;
                                        // the previous page is held until
                                        // the views below are chosen too
                                        if set_is_routing {
                                            child.choose_ahead().await;
                                        }

                                        if let Some(tx) = chosen_tx
                                            .lock()
                                            .or_poisoned()
                                            .take()
                                        {
                                            _ = tx.send(());
                                        }
                                        if let Some(tx) =
                                            full_tx.lock().or_poisoned().take()
                                        {
                                            _ = tx.send(prev_owner);
                                        }
                                        owner_where_used.with(|| {
                                            OwnedView::new(view).into_any()
                                        })
                                    })
                                });
                            // a view chosen ahead is the one this replaces
                            outlet.cancel_ahead();

                            drop(old_params);
                            drop(old_own_params);
                            drop(old_url);
                            drop(old_matched);
                            trigger
                        }
                    });
                    preloaders.push(current.preload(preloader));

                    // remove all the items lower in the tree
                    // if this match is different, all its children will also be different
                    for outlet in outlets.iter().skip(*items + 1) {
                        outlet.abort_preload();
                    }
                    outlets.truncate(*items + 1);

                    // if this children has matches, then rebuild the lower section of the tree
                    if let Some(child) = child {
                        child.build_nested_route(
                            url,
                            base,
                            preloaders,
                            outlets,
                            outer_owner,
                        );
                    } else {
                        *outlets[*items].child.0.lock().or_poisoned() = None;
                    }

                    return level;
                }

                // otherwise, set the params and URL signals,
                // then just keep rebuilding recursively, checking the remaining routes in the list
                current.matched.set(new_match);
                current.params.set(new_params);
                current.own_params.set(new_own_params);
                current.url.set(url.to_owned());
                if let Some(child) = child {
                    *items += 1;
                    child.rebuild_nested_route(
                        url,
                        base,
                        items,
                        preloaders,
                        full_loaders,
                        outlets,
                        set_is_routing,
                        level + 1,
                        outer_owner,
                    )
                } else {
                    *current.child.0.lock().or_poisoned() = None;
                    level
                }
            }
        }
    }
}

impl<Fal> Mountable for NestedRouteViewState<Fal>
where
    Fal: Render,
{
    fn unmount(&mut self) {
        self.view.unmount();
    }

    fn mount(
        &mut self,
        parent: &leptos::tachys::renderer::types::Element,
        marker: Option<&leptos::tachys::renderer::types::Node>,
    ) {
        self.view.mount(parent, marker);
    }

    fn insert_before_this(&self, child: &mut dyn Mountable) -> bool {
        self.view.insert_before_this(child)
    }

    fn elements(&self) -> Vec<tachys::renderer::types::Element> {
        self.view.elements()
    }
}

/// Keeps the owner in which a route's data was loaded (the preload owner, where
/// `LazyRoute::data()` runs) alive for as long as the view built from that data.
///
/// While the next route is loading, the current view stays mounted and can still read its
/// data. Tying the data's lifetime to the view's owner means it is only disposed once the
/// router has actually replaced the view, even if the navigation that replaced the preload
/// owner is itself superseded and aborted.
fn retain_data_owner(view_owner: &Owner, data_owner: &Owner) {
    let data_owner = data_owner.clone();
    view_owner.with(|| Owner::on_cleanup(move || drop(data_owner)));
}

fn top_level_outlet(outlets: &[RouteContext], outer_owner: &Owner) -> AnyView {
    let outlet = outlets.first().unwrap().clone();
    let child = outlet.child.clone();
    let view_fn = outlet.view_fn.clone();
    let trigger = outlet.trigger.clone();
    let outlet_owner = outer_owner.child();
    outlet_owner.with(|| {
        provide_context(child.clone());
        let outer_owner = outer_owner.clone();
        OwnedView::new(move || {
            trigger.track();
            if let Some(view) = outlet.take_ahead(&outer_owner) {
                return view;
            }
            let mut view_fn = view_fn.lock().or_poisoned();
            Suspend::new(view_fn(outer_owner.child()))
        })
        .into_any()
    })
}

/// Displays the child route nested in a parent route, allowing you to control exactly where
/// that child route is displayed. Renders nothing if there is no nested child.
#[component]
pub fn Outlet() -> impl RenderHtml
where
{
    let ChildRoute(child) = use_context()
        .expect("<Outlet/> used without RouteContext being provided.");
    let child = child.lock().or_poisoned().clone();
    let outer_owner = Owner::current().unwrap();
    child.map(|child| {
        // the view holds the count: a layout that creates its <Outlet/> again
        // only drops the previous view afterwards, so the count stays above 0
        let child = child.track_outlet();
        child.0.choose_ahead_in(&outer_owner);
        move || {
            let RenderedOutlet(child) = &child;
            child.trigger.track();
            if let Some(view) = child.take_ahead(&outer_owner) {
                return view;
            }
            let mut view_fn = child.view_fn.lock().or_poisoned();
            Suspend::new(view_fn(outer_owner.child()))
        }
    })
}

fn merge_with_parent_params(
    parent_params: Vec<ArcRwSignal<ParamsMap>>,
    params: ArcRwSignal<ParamsMap>,
) -> ArcMemo<ParamsMap> {
    ArcMemo::new(move |_| {
        let mut merged = ParamsMap::new();
        for params in parent_params.iter().chain(iter::once(&params)) {
            params.with(|params| merged.extend_decoded(params));
        }
        merged
    })
}
