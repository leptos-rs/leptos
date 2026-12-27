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
    future::{AbortHandle, Abortable, Aborted, Shared, join_all},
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
    cell::Cell,
    fmt::Debug,
    future::Future,
    iter, mem,
    pin::Pin,
    rc::Rc,
    sync::{
        Arc, Mutex,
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
    // how many navigations have occurred
    navigation: Rc<Cell<u64>>,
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
    /// once the preloaders have finished.
    fn build_outlets(&self) -> (Vec<RouteContext>, Vec<Preloader>) {
        let mut preloaders = Vec::new();
        let mut outlets = Vec::new();
        let url = self.current_url.read_untracked();
        self.match_route(url.path()).build_nested_route(
            &url,
            self.base.clone(),
            &mut preloaders,
            &mut outlets,
            &self.outer_owner,
        );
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
            notify_loaded(join_all(preloaders).await.into_iter().flatten());
        });

        NestedRouteViewState {
            path,
            current_url: self.current_url,
            outlets,
            view,
            outer_owner: self.outer_owner,
            navigation: Default::default(),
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

        *state.current_url.write_untracked() = url_snapshot;
        let navigation_id = state.navigation.get() + 1;
        state.navigation.set(navigation_id);

        if let Some(set_is_routing) = self.set_is_routing {
            set_is_routing.set(true);
        }

        let mut preloaders = Vec::new();
        let mut full_loaders = Vec::new();
        let different_level = new_match.rebuild_nested_route(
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
                || loaded.iter().any(|(_, preload)| !preload.is_aborted())
            {
                // tell each one of the outlet triggers that it's ready
                let notify = move || notify_loaded(loaded);
                if self.transition {
                    start_view_transition(different_level, is_back, notify);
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

            // outlets will not send their views if the loaders are never polled
            // the loaders are async so that they can lazy-load routes in the browser,
            // but they should always be synchronously available on the server
            join_all(preloaders)
                .now_or_never()
                .expect("async routes not supported in SSR");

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

        // outlets will not send their views if the loaders are never polled
        // the loaders are async so that they can lazy-load routes in the browser,
        // but they should always be synchronously available on the server
        join_all(preloaders)
            .now_or_never()
            .expect("async routes not supported in SSR");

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
        join_all(preloaders).now_or_never().expect(
            "lazy routes not supported with hydrate_body(); use \
             hydrate_lazy() instead",
        );
        let view = top_level_outlet(&outlets, &self.outer_owner)
            .hydrate::<FROM_SERVER>(cursor, position);

        NestedRouteViewState {
            path,
            current_url: self.current_url,
            outlets,
            view,
            outer_owner: self.outer_owner,
            navigation: Default::default(),
        }
    }

    async fn hydrate_async(
        self,
        cursor: &Cursor,
        position: &PositionState,
    ) -> Self::State {
        let path = self.current_url.read_untracked().path().to_string();
        let (outlets, preloaders) = self.build_outlets();
        join_all(preloaders).await;
        let view = top_level_outlet(&outlets, &self.outer_owner)
            .hydrate_async(cursor, position)
            .await;

        NestedRouteViewState {
            path,
            current_url: self.current_url,
            outlets,
            view,
            outer_owner: self.outer_owner,
            navigation: Default::default(),
        }
    }

    fn into_owned(self) -> Self::Owned {
        self
    }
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

type OutletViewFn = Box<dyn FnMut(Owner) -> Suspend<AnyView> + Send>;

pub(crate) struct RouteContext {
    // `None` for the fallback
    id: Option<RouteMatchId>,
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

impl<View, Child> AddNestedRoute for RouteMatch<View, Child>
where
    View: ChooseView,
    Child: MatchInterface + MatchParams,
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
        let RouteMatch {
            id,
            params,
            own_params,
            matched,
            view,
            child,
        } = self;

        // the params signal can be updated to allow the same outlet to update to changes in the
        // params, even if there's not a route match change
        let params = ArcRwSignal::new(params);
        let own_params = ArcRwSignal::new(own_params);

        // the URL signal is used for access to things like search query
        // this is provided per nested route, specifically so that navigating *away* from a route
        // does not continuing updating its URL signal, which could do things like triggering
        // resources to run again
        let url = ArcRwSignal::new(url.to_owned());

        // the matched signal will also be updated on every match
        // it's used for relative route resolution
        let matched = ArcRwSignal::new(matched);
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
                Suspend::new(Box::pin(async { ().into_any() }))
            }))),
            base: base.clone(),
            child: ChildRoute(Arc::new(Mutex::new(None))),
            owner: Arc::new(Mutex::new(None)),
            preload_owner: outer_owner.child(),
            preload_abort: Default::default(),
            full_abort: Default::default(),
            renderers: Default::default(),
            chosen: chosen.shared(),
        };
        if !outlets.is_empty() {
            let prev_index = outlets.len().saturating_sub(1);
            *outlets[prev_index].child.0.lock().or_poisoned() =
                Some(outlet.clone());
        }
        outlets.push(outlet.clone());

        // send the initial view through the channel, and recurse through the children
        let preloader = ScopedFuture::new({
            let data = id.map(|_| RouteData {
                child: outlet.child.clone(),
                params: params_including_parents,
                url: outlet.url.clone(),
                matched: Matched(matched_including_parents),
            });
            let view_fn = Arc::clone(&outlet.view_fn);
            let route_owner = Arc::clone(&outlet.owner);
            let outlet = outlet.clone();
            async move {
                outlet
                    .preload_owner
                    .with(|| {
                        if let Some(data) = &data {
                            data.provide();
                        }
                        ScopedFuture::new(view.preload())
                    })
                    .await;
                let data_owner = outlet.preload_owner.clone();
                *view_fn.lock().or_poisoned() =
                    Box::new(move |owner_where_used| {
                        *route_owner.lock().or_poisoned() =
                            Some(owner_where_used.clone());
                        retain_data_owner(&owner_where_used, &data_owner);
                        let chosen_tx = Arc::clone(&chosen_tx);
                        let view = view.clone();
                        let data = data.clone();
                        owner_where_used.with({
                            || {
                                Suspend::new(Box::pin(async move {
                                    if let Some(data) = &data {
                                        data.provide();
                                    }
                                    let view = SendWrapper::new(
                                        ScopedFuture::new(view.choose()),
                                    );
                                    let view = view.await;
                                    if let Some(tx) =
                                        chosen_tx.lock().or_poisoned().take()
                                    {
                                        _ = tx.send(());
                                    }
                                    let matched = match data {
                                        Some(data) => {
                                            data.matched.0.get_untracked()
                                        }
                                        None => "fallback".into(),
                                    };
                                    let view = MatchedRoute(matched, view);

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
            into_parts(child).build_nested_route(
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
                let RouteMatch {
                    id,
                    params: new_params,
                    own_params: new_own_params,
                    matched: new_match,
                    view,
                    child,
                } = self;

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
                        let data = id.map(|_| RouteData {
                            child: outlet.child.clone(),
                            params: params_including_parents,
                            url: current.url.clone(),
                            matched: Matched(matched_including_parents),
                        });
                        let view_fn = Arc::clone(&current.view_fn);
                        let route_owner = Arc::clone(&current.owner);
                        async move {
                            outlet
                                .preload_owner
                                .with(|| {
                                    if let Some(data) = &data {
                                        data.provide();
                                    }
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
                                    let data = data.clone();
                                    Suspend::new(Box::pin(async move {
                                        let view = SendWrapper::new(
                                            owner_where_used.with(|| {
                                                if let Some(data) = &data {
                                                    data.provide();
                                                }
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
                                    }))
                                });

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
                        into_parts(child).build_nested_route(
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
                    into_parts(child).rebuild_nested_route(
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
    let outlet = outlets.first().unwrap();
    let view_fn = outlet.view_fn.clone();
    let trigger = outlet.trigger.clone();
    let outlet_owner = outer_owner.child();
    outlet_owner.with(|| {
        let outer_owner = outer_owner.clone();
        OwnedView::new(move || {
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
        // the view holds the count: a layout that creates its <Outlet/> again
        // only drops the previous view afterwards, so the count stays above 0
        let child = child.track_outlet();
        move || {
            let RenderedOutlet(child) = &child;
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
