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
    task::AtomicWaker,
};
use leptos::{attr::any_attribute::AnyAttribute, component, oco::Oco};
use or_poisoned::OrPoisoned;
use reactive_graph::{
    computed::{ArcMemo, ScopedFuture},
    owner::{Owner, provide_context, use_context},
    signal::{ArcRwSignal, ArcTrigger},
    traits::{
        Get, GetUntracked, Notify, ReadUntracked, Set, Track, With, Write,
    },
    transition::AsyncTransition,
    wrappers::write::SignalSetter,
};
use send_wrapper::SendWrapper;
use std::{
    cell::{Cell, RefCell},
    fmt::Debug,
    future::{Future, poll_fn},
    iter, mem,
    pin::Pin,
    rc::Rc,
    sync::{Arc, Mutex, Weak},
    task::Poll,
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
    view: Rc<RefCell<EitherOf3State<(), Fal, AnyView>>>,
    // held to keep the Owner alive until the router is dropped
    #[allow(unused)]
    outer_owner: Owner,
    // how many navigations have occurred
    navigation: Rc<Cell<u64>>,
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
        let view = EitherOf3::A(()).build();
        let view = Rc::new(RefCell::new(view));
        let matched_view = match new_match {
            None => {
                // the fallback may navigate, which writes the URL signal
                drop(url);
                EitherOf3::B(fallback())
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
            ScopedFuture::new(async move {
                // notify the outlets whose views have loaded, except those
                // that a navigation has since replaced, removed or rendered
                let loaded = join_all(loaders).await.into_iter().zip(rendered);
                notify_loaded(loaded.filter_map(|(loaded, rendered)| {
                    loaded
                        .ok()
                        .filter(|_| rendered.lock().or_poisoned().is_none())
                }));
                // a navigation that started in the meantime has rendered the
                // outlets it shows (or the fallback) itself
                if navigation.get() == 0 {
                    matched_view.rebuild(&mut *view.borrow_mut());
                }
            })
        });

        NestedRouteViewState {
            path,
            current_url,
            outlets,
            view,
            outer_owner,
            navigation,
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

        match new_match {
            None => {
                EitherOf3::<(), Fal, AnyView>::B((self.fallback)())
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
                let mut full_loaders = Vec::new();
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
                Executor::spawn_local(async move {
                    let loaded = join_all(preloaders)
                        .await
                        .into_iter()
                        .flatten()
                        .collect::<Vec<_>>();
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
                // the initial load was still pending), show the view instead
                if !matches!(state.view.borrow().state, EitherOf3::C(_)) {
                    EitherOf3::<(), Fal, AnyView>::C(top_level_outlet(
                        &state.outlets,
                        &self.outer_owner,
                    ))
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
                    EitherOf3::B(fallback())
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
                    EitherOf3::B(fallback())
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
        }
    }

    fn into_owned(self) -> Self::Owned {
        self
    }
}

type OutletViewFn = Box<dyn FnMut(Owner) -> Suspend<AnyView> + Send>;

pub(crate) struct RouteContext {
    id: RouteMatchId,
    trigger: ArcTrigger,
    url: ArcRwSignal<Url>,
    params: ArcRwSignal<ParamsMap>,
    pub matched: ArcRwSignal<String>,
    base: Option<Oco<'static, str>>,
    view_fn: Arc<Mutex<OutletViewFn>>,
    owner: Arc<Mutex<Option<Owner>>>,
    preload_owner: Owner,
    child: ChildRoute,
    preload_abort: Arc<Mutex<Option<AbortHandle>>>,
    renderers: Arc<Renderers>,
    chosen: Arc<Mutex<Shared<oneshot::Receiver<()>>>>,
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
}

impl Clone for RouteContext {
    fn clone(&self) -> Self {
        Self {
            url: self.url.clone(),
            id: self.id,
            trigger: self.trigger.clone(),
            params: self.params.clone(),
            matched: self.matched.clone(),
            base: self.base.clone(),
            view_fn: Arc::clone(&self.view_fn),
            owner: Arc::clone(&self.owner),
            child: self.child.clone(),
            preload_owner: self.preload_owner.clone(),
            preload_abort: Arc::clone(&self.preload_abort),
            renderers: Arc::clone(&self.renderers),
            chosen: Arc::clone(&self.chosen),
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

/// Resolves once the view a navigation shows in an outlet has been chosen.
type FullLoader = Pin<Box<dyn Future<Output = ()>>>;

/// Counts the `<Outlet/>`s that render an outlet.
#[derive(Default)]
struct Renderers(Mutex<RenderersInner>);

#[derive(Default)]
struct RenderersInner {
    count: usize,
    waiting: Vec<Weak<AtomicWaker>>,
}

impl Renderers {
    /// Counts an `<Outlet/>` that renders the outlet, until it is cleaned up.
    fn track(this: &Arc<Self>) {
        this.0.lock().or_poisoned().count += 1;
        Owner::on_cleanup({
            let this = Arc::clone(this);
            move || {
                let waiting = {
                    let mut inner = this.0.lock().or_poisoned();
                    inner.count = inner.count.saturating_sub(1);
                    if inner.count == 0 {
                        mem::take(&mut inner.waiting)
                    } else {
                        Vec::new()
                    }
                };
                for waker in waiting.iter().filter_map(Weak::upgrade) {
                    waker.wake();
                }
            }
        });
    }

    /// Whether nothing renders the outlet (else `waker` waits for that).
    fn poll_none(&self, waker: &Arc<AtomicWaker>) -> bool {
        let mut inner = self.0.lock().or_poisoned();
        if inner.count == 0 {
            return true;
        }
        // forget the futures that no longer wait
        inner.waiting.retain(|waiting| waiting.strong_count() > 0);
        if !inner
            .waiting
            .iter()
            .any(|waiting| waiting.as_ptr() == Arc::as_ptr(waker))
        {
            inner.waiting.push(Arc::downgrade(waker));
        }
        false
    }
}

/// An outlet above another: when its view is chosen, and what renders it.
type Ancestor = (Option<Shared<oneshot::Receiver<()>>>, Arc<Renderers>);

/// Resolves once an outlet's new view is chosen, or once nothing renders it.
async fn chosen_while_rendered(
    mut chosen: oneshot::Receiver<Option<Owner>>,
    renderers: Arc<Renderers>,
    mut ancestors: Vec<Ancestor>,
) {
    let waker = Arc::new(AtomicWaker::new());
    poll_fn(|cx| {
        waker.register(cx.waker());
        if chosen.poll_unpin(cx).is_ready() {
            return Poll::Ready(());
        }
        // a view only renders its child outlet once it has been chosen, and
        // only the top-level outlet is always rendered
        for (depth, (ancestor_chosen, ancestor_renderers)) in
            ancestors.iter_mut().enumerate()
        {
            if let Some(pending) = ancestor_chosen {
                if pending.poll_unpin(cx).is_pending() {
                    return if depth > 0 && ancestor_renderers.poll_none(&waker)
                    {
                        Poll::Ready(())
                    } else {
                        Poll::Pending
                    };
                }
                *ancestor_chosen = None;
            }
        }
        if renderers.poll_none(&waker) {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    })
    .await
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
        let params = ArcRwSignal::new(self.to_params().into_iter().collect());

        // the URL signal is used for access to things like search query
        // this is provided per nested route, specifically so that navigating *away* from a route
        // does not continuing updating its URL signal, which could do things like triggering
        // resources to run again
        let url = ArcRwSignal::new(url.to_owned());

        // the matched signal will also be updated on every match
        // it's used for relative route resolution
        let matched = ArcRwSignal::new(self.as_matched().to_string());
        let (parent_params, parent_matches): (Vec<_>, Vec<_>) = outlets
            .iter()
            .map(|route| (route.params.clone(), route.matched.clone()))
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
        let (chosen_tx, chosen) = oneshot::channel();
        let chosen_tx = Mutex::new(Some(chosen_tx));

        // add this outlet to the end of the outlet stack used for diffing
        let outlet = RouteContext {
            id: self.as_id(),
            url,
            trigger: trigger.clone(),
            params,
            matched,
            view_fn: Arc::new(Mutex::new(Box::new(|_owner| {
                Suspend::new(Box::pin(async { ().into_any() }))
            }))),
            base: base.clone(),
            child: ChildRoute(Arc::new(Mutex::new(None))),
            owner: Arc::new(Mutex::new(None)),
            preload_owner: outer_owner.child(),
            preload_abort: Default::default(),
            renderers: Default::default(),
            chosen: Arc::new(Mutex::new(chosen.shared())),
        };
        if !outlets.is_empty() {
            let prev_index = outlets.len().saturating_sub(1);
            *outlets[prev_index].child.0.lock().or_poisoned() =
                Some(outlet.clone());
        }
        outlets.push(outlet.clone());

        // send the initial view through the channel, and recurse through the children
        let (view, child) = self.into_view_and_child();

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
                        let chosen_tx = chosen_tx.lock().or_poisoned().take();
                        let view = view.clone();
                        let child = child.clone();
                        let params = params.clone();
                        let url = url.clone();
                        let matched = matched.clone();
                        owner_where_used.with({
                            let matched = matched.clone();
                            || {
                                let child = child.clone();
                                Suspend::new(Box::pin(async move {
                                    provide_context(child.clone());
                                    provide_context(params.clone());
                                    provide_context(url.clone());
                                    provide_context(matched.clone());
                                    let view = SendWrapper::new(
                                        ScopedFuture::new(view.choose()),
                                    );
                                    let view = view.await;
                                    if let Some(tx) = chosen_tx {
                                        _ = tx.send(());
                                    }
                                    let view = MatchedRoute(
                                        matched.0.get_untracked(),
                                        view,
                                    );

                                    OwnedView::new(view).into_any()
                                })
                                    as Pin<
                                        Box<
                                            dyn Future<Output = AnyView> + Send,
                                        >,
                                    >)
                            }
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
            .map(|route| (route.params.clone(), route.matched.clone()))
            .unzip();

        if outlets.get(*items).is_some() && *items > 0 {
            *outlets[*items - 1].child.0.lock().or_poisoned() =
                Some(outlets[*items].clone());
        }
        let ancestors = outlets
            .iter()
            .take(*items)
            .map(|outlet| {
                (
                    Some(outlet.chosen.lock().or_poisoned().clone()),
                    Arc::clone(&outlet.renderers),
                )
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
                let new_params =
                    self.to_params().into_iter().collect::<ParamsMap>();
                let new_match = self.as_matched().to_owned();

                let (view, child) = self.into_view_and_child();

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

                    let (full_tx, full_rx) = oneshot::channel();
                    let full_tx = Mutex::new(Some(full_tx));
                    let (chosen_tx, chosen) = oneshot::channel();
                    let chosen_tx = Mutex::new(Some(chosen_tx));
                    *current.chosen.lock().or_poisoned() = chosen.shared();
                    // the router always renders the top-level outlet, while a
                    // child outlet is only rendered if its parent's view has
                    // an <Outlet/> on screen
                    full_loaders.push(if ancestors.is_empty() {
                        Box::pin(async move {
                            _ = full_rx.await;
                        })
                    } else {
                        Box::pin(chosen_while_rendered(
                            full_rx,
                            Arc::clone(&current.renderers),
                            ancestors,
                        ))
                    });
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
                                    let full_tx =
                                        full_tx.lock().or_poisoned().take();
                                    let chosen_tx =
                                        chosen_tx.lock().or_poisoned().take();
                                    let child = child.clone();
                                    let params =
                                        params_including_parents.clone();
                                    let url = url.clone();
                                    let matched = matched.clone();
                                    Suspend::new(Box::pin(async move {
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

                                        if let Some(tx) = chosen_tx {
                                            _ = tx.send(());
                                        }
                                        if let Some(tx) = full_tx {
                                            _ = tx.send(prev_owner);
                                        }
                                        owner_where_used.with(|| {
                                            OwnedView::new(view).into_any()
                                        })
                                    }))
                                });

                            drop(old_params);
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
    let outlet = outlets.first().unwrap();
    let child = outlet.child.clone();
    let view_fn = outlet.view_fn.clone();
    let trigger = outlet.trigger.clone();
    outer_owner.clone().with(|| {
        provide_context(child.clone());
        let outer_owner = outer_owner.clone();
        (move || {
            trigger.track();
            let mut view_fn = view_fn.lock().or_poisoned();
            view_fn(outer_owner.child())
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
        Renderers::track(&child.renderers);
        move || {
            child.trigger.track();
            let mut view_fn = child.view_fn.lock().or_poisoned();
            view_fn(outer_owner.child())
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

#[cfg(test)]
mod tests {
    use super::*;
    use futures::task::{ArcWake, waker};
    use std::{
        pin::pin,
        sync::atomic::{AtomicBool, Ordering},
        task::{Context, Waker},
    };

    #[derive(Default)]
    struct Woken(AtomicBool);

    impl ArcWake for Woken {
        fn wake_by_ref(this: &Arc<Self>) {
            this.0.store(true, Ordering::Relaxed);
        }
    }

    fn new_waker() -> (Arc<Woken>, Waker) {
        let woken = Arc::new(Woken::default());
        let waker = waker(Arc::clone(&woken));
        (woken, waker)
    }

    fn parent_chosen() -> Vec<Ancestor> {
        let (tx, rx) = oneshot::channel();
        _ = tx.send(());
        vec![(Some(rx.shared()), Arc::default())]
    }

    #[test]
    fn waiting_for_a_rendered_outlet_ends_once_nothing_renders_it() {
        let outlet = Owner::new();
        let renderers = Arc::<Renderers>::default();
        outlet.with(|| Renderers::track(&renderers));
        let (_chosen_tx, chosen) = oneshot::channel::<Option<Owner>>();
        let mut waiting = pin!(chosen_while_rendered(
            chosen,
            Arc::clone(&renderers),
            parent_chosen()
        ));
        let (woken, waker) = new_waker();
        let mut cx = Context::from_waker(&waker);
        assert!(waiting.as_mut().poll(&mut cx).is_pending());

        // the <Outlet/> is disposed of, and another one renders the outlet
        outlet.cleanup();
        outlet.with(|| Renderers::track(&renderers));
        assert!(waiting.as_mut().poll(&mut cx).is_pending());

        outlet.cleanup();
        assert!(woken.0.load(Ordering::Relaxed));
        assert!(waiting.as_mut().poll(&mut cx).is_ready());
    }

    #[test]
    fn waiting_for_a_rendered_outlet_leaves_no_waker_behind() {
        let outlet = Owner::new();
        let renderers = Arc::<Renderers>::default();
        outlet.with(|| Renderers::track(&renderers));
        // the navigations that replace the outlet's view, each one waiting
        // for it in a task of its own
        for _ in 0..3 {
            let (chosen_tx, chosen) = oneshot::channel::<Option<Owner>>();
            let mut waiting = pin!(chosen_while_rendered(
                chosen,
                Arc::clone(&renderers),
                parent_chosen()
            ));
            let (_, waker) = new_waker();
            let mut cx = Context::from_waker(&waker);
            assert!(waiting.as_mut().poll(&mut cx).is_pending());
            _ = chosen_tx.send(None);
            assert!(waiting.as_mut().poll(&mut cx).is_ready());
        }
        let (wakers, live) = {
            let inner = renderers.0.lock().or_poisoned();
            let live = inner.waiting.iter().filter(|w| w.strong_count() > 0);
            (inner.waiting.len(), live.count())
        };
        assert!(wakers <= 1, "{wakers} wakers");
        assert_eq!(live, 0);
    }

    #[test]
    fn waiting_for_an_outlet_does_not_end_before_its_parent_is_chosen() {
        let renderers = Arc::<Renderers>::default();
        let (_chosen_tx, chosen) = oneshot::channel::<Option<Owner>>();
        let (parent_tx, parent) = oneshot::channel();
        let mut waiting = pin!(chosen_while_rendered(
            chosen,
            Arc::clone(&renderers),
            vec![(Some(parent.shared()), Arc::default())]
        ));
        let (woken, waker) = new_waker();
        let mut cx = Context::from_waker(&waker);
        // nothing renders the outlet yet, because its parent is not on screen
        assert!(waiting.as_mut().poll(&mut cx).is_pending());

        _ = parent_tx.send(());
        assert!(woken.0.load(Ordering::Relaxed));
        assert!(waiting.as_mut().poll(&mut cx).is_ready());
    }

    #[test]
    fn waiting_for_an_outlet_ends_once_nothing_renders_an_ancestor() {
        let (_chosen_tx, chosen) = oneshot::channel::<Option<Owner>>();
        let (_middle_tx, middle) = oneshot::channel();
        let middle_renderers = Arc::<Renderers>::default();
        let renderer = Owner::new();
        renderer.with(|| Renderers::track(&middle_renderers));
        let mut ancestors = parent_chosen();
        ancestors.push((Some(middle.shared()), Arc::clone(&middle_renderers)));
        let mut waiting =
            pin!(chosen_while_rendered(chosen, Arc::default(), ancestors));
        let (woken, waker) = new_waker();
        let mut cx = Context::from_waker(&waker);
        // the view of the outlet in the middle is not chosen yet, and
        // something renders that outlet
        assert!(waiting.as_mut().poll(&mut cx).is_pending());

        renderer.cleanup();
        assert!(woken.0.load(Ordering::Relaxed));
        assert!(waiting.as_mut().poll(&mut cx).is_ready());
    }
}
