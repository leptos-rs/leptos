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
use either_of::Either;
use futures::{
    FutureExt,
    channel::oneshot,
    future::{
        AbortHandle, AbortRegistration, Abortable, Aborted, join_all, poll_fn,
    },
    task::AtomicWaker,
};
use leptos::{
    attr::any_attribute::AnyAttribute,
    component,
    error::{ErrorHook, ErrorHookFuture, set_error_hook},
    oco::Oco,
};
use or_poisoned::OrPoisoned;
use reactive_graph::{
    computed::{ArcMemo, ScopedFuture},
    effect::RenderEffect,
    graph::{ReactiveNode, ToAnySubscriber},
    owner::{Owner, StoredValue, provide_context, use_context},
    signal::ArcRwSignal,
    spawn_local_scoped_with_cancellation,
    traits::{Get, GetUntracked, ReadUntracked, Set, With, Write},
    transition::AsyncTransition,
    wrappers::write::SignalSetter,
};
use send_wrapper::SendWrapper;
use std::{
    fmt::Debug,
    future::Future,
    iter,
    ops::Deref,
    pin::Pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    task::Poll,
};
use tachys::{
    hydration::Cursor,
    reactive_graph::{OwnedView, ResolvedSuspend, Suspend},
    ssr::StreamBuilder,
    view::{
        Mountable, Position, PositionState, Render, RenderFlags, RenderHtml,
        add_attr::AddAnyAttr,
        any_view::{AnyView, IntoAny},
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
pub(crate) struct NestedRouteViewState {
    path: String,
    current_url: ArcRwSignal<Url>,
    outlets: Vec<RouteContext>,
    view: <AnyView as Render>::State,
    // held to keep the Owner alive until the router is dropped
    #[allow(unused)]
    outer_owner: Owner,
    // cancels the newest navigation
    navigation: Option<AbortHandle>,
}

impl<Loc, Defs, FalFn, Fal> NestedRoutesView<Loc, Defs, FalFn>
where
    Defs: MatchNestedRoutes,
    FalFn: FnOnce() -> Fal + Clone + Send + 'static,
    Fal: IntoAny,
{
    /// Matches `path`, with the fallback as the view if no route matches.
    fn match_route(
        &self,
        path: &str,
    ) -> RouteMatch<
        impl ChooseView + use<Loc, Defs, FalFn, Fal>,
        <Defs::Match as MatchInterface>::Child,
    > {
        let Some(route) = self.routes.match_route(path) else {
            let fallback = self.fallback.clone();
            return RouteMatch {
                id: None,
                params: Default::default(),
                own_params: Default::default(),
                matched: Default::default(),
                view: Either::Right(move || (fallback.clone())()),
                child: None,
            };
        };
        let route = into_parts(route);
        RouteMatch {
            id: route.id,
            params: route.params,
            own_params: route.own_params,
            matched: route.matched,
            view: Either::Left(route.view),
            child: route.child,
        }
    }

    /// Builds the outlets for the current URL. Their views can be rendered
    /// once they have been preloaded and installed.
    fn build_outlets(&self) -> (Vec<RouteContext>, Vec<Preloader>) {
        let mut outlets = Vec::new();
        let url = self.current_url.read_untracked();
        let mut navigation = Navigation {
            url: &url,
            base: self.base.clone(),
            outlets: &mut outlets,
            preloaders: Vec::new(),
            hold: false,
            outer_owner: &self.outer_owner,
        };
        let views =
            OutletViews::new(self.set_is_routing.is_some(), Default::default());
        navigation.push_outlet(self.match_route(url.path()), views);
        let preloaders = navigation.preloaders;
        (outlets, preloaders)
    }
}

impl<Loc, Defs, FalFn, Fal> Render for NestedRoutesView<Loc, Defs, FalFn>
where
    Loc: LocationProvider,
    Defs: MatchNestedRoutes,
    FalFn: FnOnce() -> Fal + Clone + Send + 'static,
    Fal: IntoAny,
{
    type State = NestedRouteViewState;

    fn build(self) -> Self::State {
        let path = self.current_url.read_untracked().path().to_string();
        let (outlets, preloaders) = self.build_outlets();

        // renders nothing until the views have been preloaded
        let view = self
            .outer_owner
            .with(|| top_level_outlet(&outlets, &self.outer_owner).build());
        Executor::spawn_local(async move {
            install(join_all(preloaders).await);
        });

        NestedRouteViewState {
            path,
            current_url: self.current_url,
            outlets,
            view,
            outer_owner: self.outer_owner,
            navigation: None,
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

        let new_match = self.match_route(url_snapshot.path());

        *state.current_url.write_untracked() = url_snapshot.clone();

        if let Some(set_is_routing) = self.set_is_routing {
            set_is_routing.set(true);
        }

        // holds what is on screen until the new page has loaded
        let hold = self.set_is_routing.is_some();
        let mut navigation = Navigation {
            url: &url_snapshot,
            base: self.base,
            outlets: &mut state.outlets,
            preloaders: Vec::new(),
            hold,
            outer_owner: &self.outer_owner,
        };
        let different_level = navigation.update_outlet(new_match, 0, false);
        let preloaders = navigation.preloaders;

        let location = self.location.clone();
        let is_back = location
            .as_ref()
            .map(|nav| nav.is_back().get_untracked())
            .unwrap_or(false);

        let mut outlets = state
            .outlets
            .iter()
            .map(|outlet| (outlet.views.clone(), outlet.status.clone()))
            .collect::<Vec<_>>();
        if hold {
            // off screen, no view has to wait for the others
            for preloader in preloaders {
                Executor::spawn_local(async move {
                    install([preloader.await]);
                });
            }
        } else {
            // the views below the new one load on screen
            outlets.truncate(usize::from(different_level) + 1);
            // a navigation that only changes params has no preloads
            let reuses_every_outlet = preloaders.is_empty();
            Executor::spawn_local(async move {
                let loaded = join_all(preloaders).await;
                // a later navigation may have replaced or removed every
                // outlet this one loaded, which leaves nothing to show
                if reuses_every_outlet
                    || loaded
                        .iter()
                        .flatten()
                        .any(|view| !view.abort.is_aborted())
                {
                    let show = move || install(loaded);
                    if self.transition {
                        start_view_transition(different_level, is_back, show);
                    } else {
                        show();
                    }
                }
            });
        }

        let navigation = async move {
            wait_until_loaded(&outlets).await;
            if hold {
                if self.transition {
                    // the topmost outlet that shows another view
                    let level = outlets
                        .iter()
                        .position(|(_, status)| status.is_held())
                        .map_or(different_level, |level| level as u8);
                    let (ready_tx, ready) = oneshot::channel();
                    start_view_transition(level, is_back, move || {
                        _ = ready_tx.send(());
                    });
                    _ = ready.await;
                    // an <Outlet/> can have been created again by now
                    wait_until_loaded(&outlets).await;
                }
                for (views, status) in &outlets {
                    views.show(status);
                }
                // lets the <Outlet/>s on screen render the views, or choose them
                // again if what they were chosen from has changed just now
                Executor::tick().await;
                wait_until_loaded(&outlets).await;
            }
            if let Some(loc) = location {
                loc.ready_to_complete();
                // lets the URL change before the setter, which may navigate
                Executor::tick().await;
            }
            if let Some(set_is_routing) = self.set_is_routing {
                set_is_routing.set(false);
            }
        };
        let (handle, registration) = AbortHandle::new_pair();
        if let Some(previous) = state.navigation.replace(handle) {
            previous.abort();
        }
        Executor::spawn_local(
            Abortable::new(navigation, registration).map(drop),
        );
    }
}

impl<Loc, Defs, Fal, FalFn> AddAnyAttr for NestedRoutesView<Loc, Defs, FalFn>
where
    Loc: LocationProvider + Send,
    Defs: MatchNestedRoutes + Send + 'static,
    FalFn: FnOnce() -> Fal + Clone + Send + 'static,
    Fal: IntoAny + 'static,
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
    FalFn: FnOnce() -> Fal + Clone + Send + 'static,
    Fal: IntoAny + 'static,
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
            let (outlets, preloaders) = self.build_outlets();

            // the loaders are async so that they can lazy-load routes in the browser,
            // but they should always be synchronously available on the server
            install(
                join_all(preloaders)
                    .now_or_never()
                    .expect("async routes not supported in SSR"),
            );

            top_level_outlet(&outlets, &self.outer_owner).to_html_with_buf(
                buf,
                position,
                flags,
                extra_attrs,
            );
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
        let (outlets, preloaders) = self.build_outlets();

        let preload_owners = outlets
            .iter()
            .map(|o| o.preload_owner.clone())
            .collect::<Vec<_>>();
        self.outer_owner
            .with(|| Owner::on_cleanup(move || drop(preload_owners)));

        // the loaders are async so that they can lazy-load routes in the browser,
        // but they should always be synchronously available on the server
        install(
            join_all(preloaders)
                .now_or_never()
                .expect("async routes not supported in SSR"),
        );

        top_level_outlet(&outlets, &self.outer_owner)
            .to_html_async_with_buf::<OUT_OF_ORDER>(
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
        let path = self.current_url.read_untracked().path().to_string();
        let (outlets, preloaders) = self.build_outlets();
        install(join_all(preloaders).now_or_never().expect(
            "lazy routes not supported with hydrate_body(); use \
             hydrate_lazy() instead",
        ));
        let view = top_level_outlet(&outlets, &self.outer_owner)
            .hydrate::<FROM_SERVER>(cursor, position);

        NestedRouteViewState {
            path,
            current_url: self.current_url,
            outlets,
            view,
            outer_owner: self.outer_owner,
            navigation: None,
        }
    }

    async fn hydrate_async(
        self,
        cursor: &Cursor,
        position: &PositionState,
    ) -> Self::State {
        let path = self.current_url.read_untracked().path().to_string();
        let (outlets, preloaders) = self.build_outlets();
        install(join_all(preloaders).await);
        let view = top_level_outlet(&outlets, &self.outer_owner)
            .hydrate_async(cursor, position)
            .await;

        NestedRouteViewState {
            path,
            current_url: self.current_url,
            outlets,
            view,
            outer_owner: self.outer_owner,
            navigation: None,
        }
    }

    fn into_owned(self) -> Self::Owned {
        self
    }
}

/// What the router knows about an outlet: the match that it shows, or that it
/// will show once a navigation has loaded it.
pub(crate) struct RouteContext {
    // `None` for the fallback
    id: Option<RouteMatchId>,
    url: ArcRwSignal<Url>,
    params: ArcRwSignal<ParamsMap>,
    own_params: ArcRwSignal<ParamsMap>,
    pub matched: ArcRwSignal<String>,
    base: Option<Oco<'static, str>>,
    preload_owner: Owner,
    // the outlet below, for the <Outlet/>s that the view of this match creates
    child: ChildRoute,
    preload_abort: AbortHandle,
    status: Arc<ViewStatus>,
    views: Arc<OutletViews>,
}

#[derive(Clone, Default)]
pub(crate) struct ChildRoute(Arc<Mutex<Option<Arc<OutletViews>>>>);

impl Debug for RouteContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RouteContext")
            .field("id", &self.id)
            .field("url", &self.url)
            .field("params", &self.params)
            .field("matched", &self.matched)
            .field("base", &self.base)
            .finish_non_exhaustive()
    }
}

impl Drop for RouteContext {
    /// Gives up the view of this match, unless it is on screen.
    fn drop(&mut self) {
        self.preload_abort.abort();
        if self.views.next.read_untracked().is_some() {
            self.views.next.set(None);
        }
    }
}

impl RouteContext {
    /// Preloads `view`, after which it can be chosen.
    fn preload(
        &self,
        view: impl ChooseView,
        data: Option<RouteData>,
        hold: bool,
        registration: AbortRegistration,
    ) -> Preloader {
        let views = Arc::clone(&self.views);
        let status = Arc::clone(&self.status);
        let data_owner = self.preload_owner.clone();
        let abort = self.preload_abort.clone();
        let preload = async move {
            data_owner
                .with(|| {
                    if let Some(data) = &data {
                        data.provide();
                    }
                    ScopedFuture::new(load(hold, || view.preload()))
                })
                .await;
            let choose: ChooseFn = Box::new(move |owner| {
                retain_data_owner(&owner, &data_owner);
                let view = view.clone();
                let data = data.clone();
                Box::pin(async move {
                    let view = SendWrapper::new(owner.with(|| {
                        if let Some(data) = &data {
                            data.provide();
                        }
                        ScopedFuture::new(view.choose())
                    }))
                    .await;
                    let matched = match data {
                        Some(data) => data.matched.0.get_untracked(),
                        None => "fallback".into(),
                    };
                    owner.with(|| {
                        OwnedView::new(MatchedRoute(matched, view)).into_any()
                    })
                })
            });
            let choose = Mutex::new(choose);
            PreloadedView {
                views,
                view: Arc::new(RouteView { status, choose }),
                abort,
            }
        };
        Box::pin(Abortable::new(ScopedFuture::new(preload), registration))
    }
}

/// The views of an outlet, for the `<Outlet/>`s that render it.
struct OutletViews {
    /// The view on screen.
    current: ArcRwSignal<Option<Arc<RouteView>>>,
    /// The view that a navigation loads off screen, and that will replace
    /// `current` once the whole page has loaded.
    next: ArcRwSignal<Option<Arc<RouteView>>>,
    /// Whether the view on screen stays there until another one has loaded,
    /// which is the case with `set_is_routing`.
    hold: bool,
    renderers: AtomicUsize,
    /// Wakes the newest navigation, which waits for its views.
    waker: Arc<AtomicWaker>,
}

impl OutletViews {
    fn new(hold: bool, waker: Arc<AtomicWaker>) -> Arc<Self> {
        Arc::new(Self {
            current: Default::default(),
            next: Default::default(),
            hold,
            renderers: Default::default(),
            waker,
        })
    }

    /// Creates the views of the outlet below this one.
    fn below(&self) -> Arc<Self> {
        Self::new(self.hold, Arc::clone(&self.waker))
    }

    /// Puts the view with this `status` on screen, or lets it go there as soon
    /// as it has been preloaded.
    fn show(&self, status: &ViewStatus) {
        if status.is_held.swap(false, Ordering::Relaxed) {
            // untracked, as `NextView` keeps the view until it is rendered
            let next = self.next.write_untracked().take();
            self.current.set(next);
        }
    }

    /// Chooses `view` for an `<Outlet/>`, and waits for the resources that the
    /// view creates if `wait` is set.
    ///
    /// The current observer is subscribed to what choosing the view reads
    /// before this waits, so that it can choose the view again.
    fn choose(
        &self,
        view: &RouteView,
        owner: Owner,
        wait: bool,
    ) -> impl Future<Output = ResolvedSuspend<AnyView>> + Send + use<> {
        let choice = Choice::new(view, self);
        let chosen = Suspend::new(view.choose.lock().or_poisoned()(owner));
        async move {
            let chosen = load(wait, || chosen.resolve_ahead()).await;
            choice.finish();
            chosen
        }
    }
}

/// The view of a match, once it has been preloaded.
struct RouteView {
    status: Arc<ViewStatus>,
    choose: Mutex<ChooseFn>,
}

type ChooseFn = Box<dyn FnMut(Owner) -> ChosenView + Send>;

type ChosenView = Pin<Box<dyn Future<Output = AnyView> + Send>>;

/// How far the view of a match has got.
#[derive(Default)]
struct ViewStatus {
    /// Whether a navigation keeps the view off screen.
    is_held: AtomicBool,
    /// Whether an `<Outlet/>` has begun to render the view on screen.
    is_on_screen: AtomicBool,
    /// Whether an `<Outlet/>` has chosen the view at least once.
    is_chosen: AtomicBool,
    /// How many `<Outlet/>`s are choosing the view.
    pending_choices: AtomicUsize,
}

impl ViewStatus {
    fn is_held(&self) -> bool {
        self.is_held.load(Ordering::Relaxed)
    }

    fn is_on_screen(&self) -> bool {
        self.is_on_screen.load(Ordering::Relaxed)
    }

    fn is_loaded(&self) -> bool {
        self.is_chosen.load(Ordering::Relaxed)
            && self.pending_choices.load(Ordering::Relaxed) == 0
    }
}

/// An `<Outlet/>` choosing a view. Dropping this gives up.
struct Choice {
    status: Arc<ViewStatus>,
    waker: Arc<AtomicWaker>,
}

impl Choice {
    fn new(view: &RouteView, views: &OutletViews) -> Self {
        view.status.pending_choices.fetch_add(1, Ordering::Relaxed);
        Self {
            status: Arc::clone(&view.status),
            waker: Arc::clone(&views.waker),
        }
    }

    fn finish(self) {
        self.status.is_chosen.store(true, Ordering::Relaxed);
    }
}

impl Drop for Choice {
    fn drop(&mut self) {
        self.status.pending_choices.fetch_sub(1, Ordering::Relaxed);
        self.waker.wake();
    }
}

/// Waits until the new views of `outlets` have loaded, from the top down to the
/// first outlet that nothing renders.
async fn wait_until_loaded(outlets: &[(Arc<OutletViews>, Arc<ViewStatus>)]) {
    poll_fn(|cx| {
        outlets[0].0.waker.register(cx.waker());
        // a view creates its <Outlet/>s while it is being chosen
        let mut rendered = outlets.iter().take_while(|(views, _)| {
            views.renderers.load(Ordering::Relaxed) > 0
        });
        if rendered.all(|(_, status)| status.is_loaded()) {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    })
    .await
}

/// What a route provides to its view.
#[derive(Clone)]
struct RouteData {
    child: ChildRoute,
    params: ArcMemo<ParamsMap>,
    url: ArcRwSignal<Url>,
    matched: Matched,
}

impl RouteData {
    fn provide(&self) {
        provide_context(self.child.clone());
        provide_context(self.params.clone());
        provide_context(self.url.clone());
        provide_context(self.matched.clone());
    }
}

/// Runs `action`, and waits for the resources that it creates if `wait` is set.
async fn load<Fut: Future>(
    wait: bool,
    action: impl FnOnce() -> Fut,
) -> Fut::Output {
    if wait {
        AsyncTransition::run(action).await
    } else {
        action().await
    }
}

/// Preloads a view, or resolves with `Err` if a later navigation has replaced
/// it in the meantime.
type Preloader = Pin<Box<dyn Future<Output = Result<PreloadedView, Aborted>>>>;

struct PreloadedView {
    views: Arc<OutletViews>,
    view: Arc<RouteView>,
    abort: AbortHandle,
}

/// Lets the outlets choose their preloaded views, except those that a later
/// navigation has replaced since.
fn install(
    preloaded: impl IntoIterator<Item = Result<PreloadedView, Aborted>>,
) {
    for PreloadedView { views, view, abort } in preloaded.into_iter().flatten()
    {
        if abort.is_aborted() {
            continue;
        }
        if view.status.is_held() {
            views.next.set(Some(view));
        } else {
            views.current.set(Some(view));
        }
    }
}

/// The parts of a match, or the fallback.
struct RouteMatch<View, Child> {
    /// `None` for the fallback.
    id: Option<RouteMatchId>,
    params: ParamsMap,
    own_params: ParamsMap,
    matched: String,
    view: View,
    child: Option<Child>,
}

fn into_parts<Match>(route: Match) -> RouteMatch<impl ChooseView, Match::Child>
where
    Match: MatchInterface + MatchParams,
{
    let id = Some(route.as_id());
    let matched = route.as_matched().to_owned();
    let params = route.to_params();
    let (view, child) = route.into_view_and_child();
    // the params of a match include those of the matches below it
    let child_len = child.as_ref().map_or(0, |child| child.to_params().len());
    let own_len = params.len().saturating_sub(child_len);
    RouteMatch {
        id,
        own_params: params.iter().take(own_len).cloned().collect(),
        params: params.into_iter().collect(),
        matched,
        view,
        child,
    }
}

/// Updates the outlets of a `<Routes>` to a new match.
struct Navigation<'a> {
    url: &'a Url,
    base: Option<Oco<'static, str>>,
    outlets: &'a mut Vec<RouteContext>,
    preloaders: Vec<Preloader>,
    /// Whether the new views stay off screen until all of them have loaded.
    hold: bool,
    outer_owner: &'a Owner,
}

impl Navigation<'_> {
    /// Adds an outlet with a new view, and those below it.
    fn push_outlet(
        &mut self,
        route: RouteMatch<impl ChooseView, impl MatchInterface + MatchParams>,
        views: Arc<OutletViews>,
    ) {
        let (parent_params, parent_matches): (Vec<_>, Vec<_>) = self
            .outlets
            .iter()
            .map(|route| (route.own_params.clone(), route.matched.clone()))
            .unzip();

        let (preload_abort, registration) = AbortHandle::new_pair();
        let outlet = RouteContext {
            id: route.id,
            // the URL signal is used for access to things like search query
            // this is provided per nested route, specifically so that navigating *away* from a route
            // does not continuing updating its URL signal, which could do things like triggering
            // resources to run again
            url: ArcRwSignal::new(self.url.to_owned()),
            // the params signal can be updated to allow the same outlet to update to changes in the
            // params, even if there's not a route match change
            params: ArcRwSignal::new(route.params),
            own_params: ArcRwSignal::new(route.own_params),
            // the matched signal will also be updated on every match
            // it's used for relative route resolution
            matched: ArcRwSignal::new(route.matched),
            base: self.base.clone(),
            preload_owner: self.outer_owner.child(),
            child: Default::default(),
            preload_abort,
            status: Arc::new(ViewStatus {
                is_held: self.hold.into(),
                ..Default::default()
            }),
            views,
        };
        if let Some(parent) = self.outlets.last() {
            *parent.child.0.lock().or_poisoned() =
                Some(Arc::clone(&outlet.views));
        }

        // the fallback of a nested <Routes> keeps the data of the route around it
        let data = route.id.map(|_| RouteData {
            child: outlet.child.clone(),
            params: merge_with_parent_params(
                parent_params,
                outlet.params.clone(),
            ),
            url: outlet.url.clone(),
            matched: Matched(ArcMemo::new({
                let matched = outlet.matched.clone();
                move |_| {
                    parent_matches
                        .iter()
                        .map(|matched| matched.get())
                        .chain(iter::once(matched.get()))
                        .collect::<String>()
                }
            })),
        });
        self.preloaders.push(outlet.preload(
            route.view,
            data,
            self.hold,
            registration,
        ));

        let child = route
            .child
            .map(|child| (into_parts(child), outlet.views.below()));
        self.outlets.push(outlet);
        if let Some((child, views)) = child {
            self.push_outlet(child, views);
        }
    }

    /// Updates the outlet at `level` and those below it. Returns the level of
    /// the first one with a new view, or of the last one if there is none.
    fn update_outlet(
        &mut self,
        route: RouteMatch<impl ChooseView, impl MatchInterface + MatchParams>,
        level: u8,
        parent_params_changed: bool,
    ) -> u8 {
        let index = usize::from(level);
        let current = &self.outlets[index];
        let params_changed = parent_params_changed
            || *current.own_params.read_untracked() != route.own_params;

        // a unique ID for each route, which allows us to compare when we get new matches
        // if two IDs are the same, we do not rerender, but only update the params
        // if the IDs are different, we need to replace the remainder of the tree: if this match is
        // different, all its children will also be different
        //
        // a view that has not been on screen yet is also replaced if its params have changed, so
        // that what it first shows is chosen with the new ones
        if route.id != current.id
            || (self.hold && params_changed && !current.status.is_on_screen())
        {
            let views = Arc::clone(&current.views);
            self.outlets.truncate(index);
            self.push_outlet(route, views);
            return level;
        }

        // otherwise, set the params and URL signals,
        // then just keep rebuilding recursively, checking the remaining routes in the list
        current.matched.set(route.matched);
        current.params.set(route.params);
        current.own_params.set(route.own_params);
        current.url.set(self.url.to_owned());
        match route.child {
            Some(child) if self.outlets.len() > index + 1 => {
                self.update_outlet(into_parts(child), level + 1, params_changed)
            }
            Some(child) => {
                let views = current.views.below();
                self.push_outlet(into_parts(child), views);
                level + 1
            }
            None => {
                *current.child.0.lock().or_poisoned() = None;
                level
            }
        }
    }
}

impl Mountable for NestedRouteViewState {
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
    let views = Arc::clone(&outlets[0].views);
    outer_owner.child().with(|| {
        OwnedView::new(render_outlet(views, outer_owner.clone())).into_any()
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
    child.map(|views| render_outlet(views, outer_owner))
}

/// Renders the current view of an outlet, and prepares the next one off screen.
fn render_outlet(
    views: Arc<OutletViews>,
    owner: Owner,
) -> impl FnMut() -> Suspend<AnyView> + Send {
    // the view holds the count: a layout that creates its <Outlet/> again
    // only drops the previous view afterwards, so the count stays above 0
    let views = RenderedOutlet::new(views);
    let next = views.hold.then(|| NextView::new(&views, &owner));
    let mut has_rendered = false;
    move || {
        let Some(view) = views.current.get() else {
            return Suspend::new(async { ().into_any() });
        };
        view.status.is_on_screen.store(true, Ordering::Relaxed);
        let wait = views.hold && has_rendered;
        has_rendered = true;
        let prepared = next.as_ref().and_then(|next| next.take(&view));
        let (owner, chosen) = match prepared {
            Some((owner, chosen)) => {
                (owner, Suspend::resolved(chosen.into_inner()))
            }
            None => {
                let owner = owner.child();
                let chosen = views.choose(&view, owner.clone(), wait);
                (owner, Suspend::new(async { chosen.await.into_inner() }))
            }
        };
        // a `Suspend` in the view that replaces this one can keep this one on
        // screen, for which it keeps the values of this run
        StoredValue::new(owner);
        chosen
    }
}

/// An outlet that an `<Outlet/>` renders, counted until this is dropped.
struct RenderedOutlet(Arc<OutletViews>);

impl RenderedOutlet {
    fn new(views: Arc<OutletViews>) -> Self {
        views.renderers.fetch_add(1, Ordering::Relaxed);
        Self(views)
    }
}

impl Deref for RenderedOutlet {
    type Target = Arc<OutletViews>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Drop for RenderedOutlet {
    fn drop(&mut self) {
        self.renderers.fetch_sub(1, Ordering::Relaxed);
        self.waker.wake();
    }
}

/// Chooses the next view of an outlet off screen, for the `<Outlet/>` that
/// renders it later.
struct NextView(RenderEffect<Option<PreparedView>>);

struct PreparedView {
    view: Arc<RouteView>,
    owner: Owner,
    chosen: oneshot::Receiver<ResolvedSuspend<AnyView>>,
}

impl NextView {
    fn new(views: &Arc<OutletViews>, owner: &Owner) -> Self {
        let views = Arc::clone(views);
        let owner = owner.clone();
        let error_hook = use_context::<Arc<dyn ErrorHook>>();
        Self(RenderEffect::new(move |_| {
            let view = views.next.get()?;
            let owner = owner.child();
            let chosen = views.choose(&view, owner.clone(), true);
            let (tx, rx) = oneshot::channel();
            let _hook = error_hook.clone().map(set_error_hook);
            spawn_local_scoped_with_cancellation(ErrorHookFuture::new(
                async move {
                    _ = tx.send(chosen.await);
                },
            ));
            Some(PreparedView {
                view,
                owner,
                chosen: rx,
            })
        }))
    }

    /// The view and its owner, if this has chosen `view`.
    fn take(
        &self,
        view: &Arc<RouteView>,
    ) -> Option<(Owner, ResolvedSuspend<AnyView>)> {
        let subscriber = self.0.to_any_subscriber();
        if subscriber.update_if_necessary() {
            // what the view was chosen from has changed just now; this still
            // has to run again, so that it follows `next`
            subscriber.mark_dirty();
            return None;
        }
        let mut next = self
            .0
            .with_value_mut(|next| {
                next.take_if(|next| Arc::ptr_eq(&next.view, view))
            })
            .flatten()?;
        let chosen = next.chosen.try_recv().ok().flatten()?;
        Some((next.owner, chosen))
    }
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
