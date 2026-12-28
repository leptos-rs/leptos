use crate::{FromEncodedStr, IntoEncodedString};
#[cfg(feature = "serde-lite")]
use codee::SerdeLite;
#[cfg(feature = "rkyv")]
use codee::binary::RkyvCodec;
#[cfg(feature = "serde-wasm-bindgen")]
use codee::string::JsonSerdeWasmCodec;
#[cfg(feature = "miniserde")]
use codee::string::MiniserdeCodec;
use codee::{
    Decoder, Encoder,
    string::{FromToStringCodec, JsonSerdeCodec},
};
use core::{fmt::Debug, marker::PhantomData};
use futures::Future;
use hydration_context::{SerializedDataId, SharedContext};
use reactive_graph::{
    computed::{
        ArcAsyncDerived, ArcMemo, AsyncDerived, AsyncDerivedFuture,
        AsyncDerivedRefFuture,
    },
    graph::{Source, ToAnySubscriber},
    owner::Owner,
    prelude::*,
    signal::{ArcRwSignal, RwSignal},
};
use std::{
    cell::RefCell,
    future::{IntoFuture, pending},
    ops::{Deref, DerefMut},
    panic::Location,
    sync::{Arc, Weak, atomic::AtomicBool},
};

thread_local! {
    /// The number of live [`SuppressResourceLoad`] guards on this thread, and
    /// the suppression scope they keep open. Nested guards share the scope of
    /// the outermost one, so a counter is used to close it only when that one
    /// drops.
    static SUPPRESSION: RefCell<(usize, Option<Arc<()>>)> =
        const { RefCell::new((0, None)) };
}

/// Returns the suppression scope kept open by the live [`SuppressResourceLoad`]
/// guards on the current thread, or an empty [`Weak`] if there are none.
///
/// Resources capture this when they are created and check it with
/// [`suppressing_resource_load`] when their fetcher future is first polled,
/// which can happen later and on another thread.
pub(crate) fn suppression_scope() -> Weak<()> {
    SUPPRESSION.with_borrow(|(_, scope)| {
        scope.as_ref().map(Arc::downgrade).unwrap_or_default()
    })
}

/// Returns whether `scope` (from [`suppression_scope`]) is still open, i.e.
/// whether the guards that opened it are still alive.
pub(crate) fn suppressing_resource_load(scope: &Weak<()>) -> bool {
    scope.strong_count() > 0
}

/// Used to prevent resources from actually loading, in environments (like server route generation)
/// where they are not needed.
///
/// This applies to resources created on the current thread while the guard is
/// alive: they do not load if their fetcher future is first polled before the
/// guard drops, on whichever thread that happens. Resources created on other
/// threads, such as by a render running concurrently with route generation,
/// are not affected. The guard should be dropped on the thread that created it.
///
/// Guards are reentrant: nesting two of them keeps suppression active until the
/// outermost guard is dropped.
pub struct SuppressResourceLoad;

impl SuppressResourceLoad {
    /// Prevents resources created on this thread from loading until this (and
    /// any outer guard) is dropped.
    pub fn new() -> Self {
        SUPPRESSION.with_borrow_mut(|(count, scope)| {
            *count += 1;
            scope.get_or_insert_with(Arc::default);
        });
        Self
    }
}

impl Default for SuppressResourceLoad {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for SuppressResourceLoad {
    fn drop(&mut self) {
        SUPPRESSION.with_borrow_mut(|(count, scope)| {
            *count = count.saturating_sub(1);
            if *count == 0 {
                *scope = None;
            }
        });
    }
}

/// A reference-counted asynchronous resource.
///
/// Resources allow asynchronously loading data and serializing it from the server to the client,
/// so that it loads on the server, and is then deserialized on the client. This improves
/// performance by beginning data loading on the server when the request is made, rather than
/// beginning it on the client after WASM has been loaded.
///
/// You can access the value of the resource either synchronously using `.get()` or asynchronously
/// using `.await`.
pub struct ArcResource<T, Ser = JsonSerdeCodec> {
    ser: PhantomData<Ser>,
    refetch: ArcRwSignal<usize>,
    data: ArcAsyncDerived<T>,
    #[cfg(any(debug_assertions, leptos_debuginfo))]
    defined_at: &'static Location<'static>,
}

impl<T, Ser> Debug for ArcResource<T, Ser> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut d = f.debug_struct("ArcResource");
        d.field("ser", &self.ser).field("data", &self.data);
        #[cfg(any(debug_assertions, leptos_debuginfo))]
        d.field("defined_at", self.defined_at);
        d.finish_non_exhaustive()
    }
}

impl<T, Ser> From<ArcResource<T, Ser>> for Resource<T, Ser>
where
    T: Send + Sync,
{
    #[track_caller]
    fn from(arc_resource: ArcResource<T, Ser>) -> Self {
        Resource {
            ser: PhantomData,
            data: arc_resource.data.into(),
            refetch: arc_resource.refetch.into(),
            #[cfg(any(debug_assertions, leptos_debuginfo))]
            defined_at: Location::caller(),
        }
    }
}

impl<T, Ser> From<Resource<T, Ser>> for ArcResource<T, Ser>
where
    T: Send + Sync,
{
    #[track_caller]
    fn from(resource: Resource<T, Ser>) -> Self {
        ArcResource {
            ser: PhantomData,
            data: resource.data.into(),
            refetch: resource.refetch.into(),
            #[cfg(any(debug_assertions, leptos_debuginfo))]
            defined_at: Location::caller(),
        }
    }
}

impl<T, Ser> DefinedAt for ArcResource<T, Ser> {
    fn defined_at(&self) -> Option<&'static Location<'static>> {
        #[cfg(any(debug_assertions, leptos_debuginfo))]
        {
            Some(self.defined_at)
        }
        #[cfg(not(any(debug_assertions, leptos_debuginfo)))]
        {
            None
        }
    }
}

impl<T, Ser> Clone for ArcResource<T, Ser> {
    fn clone(&self) -> Self {
        Self {
            ser: self.ser,
            refetch: self.refetch.clone(),
            data: self.data.clone(),
            #[cfg(any(debug_assertions, leptos_debuginfo))]
            defined_at: self.defined_at,
        }
    }
}

impl<T, Ser> Deref for ArcResource<T, Ser> {
    type Target = ArcAsyncDerived<T>;

    fn deref(&self) -> &Self::Target {
        &self.data
    }
}

impl<T, Ser> Track for ArcResource<T, Ser>
where
    T: 'static,
{
    fn track(&self) {
        self.data.track();
    }
}

impl<T, Ser> Notify for ArcResource<T, Ser>
where
    T: 'static,
{
    fn notify(&self) {
        self.data.notify()
    }
}

impl<T, Ser> Write for ArcResource<T, Ser>
where
    T: 'static,
{
    type Value = Option<T>;

    fn try_write(&self) -> Option<impl UntrackableGuard<Target = Self::Value>> {
        self.data.try_write()
    }

    fn try_write_untracked(
        &self,
    ) -> Option<impl DerefMut<Target = Self::Value>> {
        self.data.try_write_untracked()
    }
}

#[cfg(debug_assertions)]
thread_local! {
    static RESOURCE_SOURCE_SIGNAL_ACTIVE: AtomicBool = const { AtomicBool::new(false) };
}

#[cfg(debug_assertions)]
/// Returns whether the current thread is currently running a resource source signal.
pub fn in_resource_source_signal() -> bool {
    RESOURCE_SOURCE_SIGNAL_ACTIVE
        .with(|scope| scope.load(std::sync::atomic::Ordering::Relaxed))
}

/// Set a static to true whilst running the given function.
/// [`is_in_effect_scope`] will return true whilst the function is running.
fn run_in_resource_source_signal<T>(fun: impl FnOnce() -> T) -> T {
    #[cfg(debug_assertions)]
    {
        // For the theoretical nested case, set back to initial value rather than false:
        let initial = RESOURCE_SOURCE_SIGNAL_ACTIVE.with(|scope| {
            scope.swap(true, std::sync::atomic::Ordering::Relaxed)
        });
        let result = fun();
        RESOURCE_SOURCE_SIGNAL_ACTIVE.with(|scope| {
            scope.store(initial, std::sync::atomic::Ordering::Relaxed)
        });
        result
    }
    #[cfg(not(debug_assertions))]
    {
        fun()
    }
}

impl<T, Ser> ReadUntracked for ArcResource<T, Ser>
where
    T: 'static,
{
    type Value = <ArcAsyncDerived<T> as ReadUntracked>::Value;

    #[track_caller]
    fn try_read_untracked(&self) -> Option<Self::Value> {
        #[cfg(all(feature = "hydration", debug_assertions))]
        {
            use reactive_graph::{
                computed::suspense::SuspenseContext, effect::in_effect_scope,
                owner::use_context,
            };
            if !in_effect_scope()
                && !in_resource_source_signal()
                && use_context::<SuspenseContext>().is_none()
            {
                let location = std::panic::Location::caller();
                reactive_graph::log_warning(format_args!(
                    "At {location}, you are reading a resource in `hydrate` \
                     mode outside a <Suspense/> or <Transition/> or effect. \
                     This can cause hydration mismatch errors and loses out \
                     on a significant performance optimization. To fix this \
                     issue, you can either: \n1. Wrap the place where you \
                     read the resource in a <Suspense/> or <Transition/> \
                     component, or \n2. Switch to using \
                     ArcLocalResource::new(), which will wait to load the \
                     resource until the app is hydrated on the client side. \
                     (This will have worse performance in most cases.)",
                ));
            }
        }
        self.data.try_read_untracked()
    }
}

impl<T, Ser> ArcResource<T, Ser>
where
    Ser: Encoder<T> + Decoder<T>,
    <Ser as Encoder<T>>::Error: Debug,
    <Ser as Decoder<T>>::Error: Debug,
    <<Ser as Decoder<T>>::Encoded as FromEncodedStr>::DecodingError: Debug,
    <Ser as Encoder<T>>::Encoded: IntoEncodedString,
    <Ser as Decoder<T>>::Encoded: FromEncodedStr,
{
    /// Creates a new resource with the encoding `Ser`.
    ///
    /// This takes a `source` function and a `fetcher`. The resource memoizes and reactively tracks
    /// the value returned by `source`. Whenever that value changes, it will run the `fetcher` to
    /// generate a new [`Future`] to load data.
    ///
    /// On creation, if you are on the server, this will run the `fetcher` once to generate
    /// a `Future` whose value will be serialized from the server to the client. If you are on
    /// the client, the initial value will be deserialized without re-running that async task.
    ///
    /// If `blocking` is `true`, this is a blocking resource.
    ///
    /// Blocking resources prevent any of the HTTP response from being sent until they have loaded.
    /// This is useful if you need their data to set HTML document metadata or information that
    /// needs to appear in HTTP headers.
    #[track_caller]
    pub fn new_with_options<S, Fut>(
        source: impl SignalOrFn<Output = S> + Send + Sync + 'static,
        fetcher: impl Fn(S) -> Fut + Send + Sync + 'static,
        #[allow(unused)] // this is used with `feature = "ssr"`
        blocking: bool,
    ) -> ArcResource<T, Ser>
    where
        S: PartialEq + Clone + Send + Sync + 'static,
        T: Send + Sync + 'static,
        Fut: Future<Output = T> + Send + 'static,
    {
        let shared_context = Owner::current_shared_context();
        let id = shared_context
            .as_ref()
            .map(|sc| Owner::next_serialized_data_id(&**sc))
            .unwrap_or_default();

        let initial = initial_value::<T, Ser>(&id, shared_context.as_ref());
        let is_ready = initial.is_some();

        let refetch = ArcRwSignal::new(0);
        let source = ArcMemo::new({
            let refetch = refetch.clone();
            move |_| {
                (
                    refetch.get(),
                    run_in_resource_source_signal(|| source.run()),
                )
            }
        });
        let suppression = suppression_scope();
        let fun = {
            let source = source.clone();
            move || {
                let (_, source) = source.get();
                let fut = fetcher(source);
                let suppression = suppression.clone();
                async move {
                    if suppressing_resource_load(&suppression) {
                        pending().await
                    } else {
                        fut.await
                    }
                }
            }
        };

        let data = ArcAsyncDerived::new_with_manual_dependencies(
            initial, fun, &source,
        );
        if is_ready {
            source.with_untracked(|_| ());
            source.add_subscriber(data.to_any_subscriber());
        }

        #[cfg(feature = "ssr")]
        if let Some(shared_context) = shared_context {
            let value = data.clone();
            let ready_fut = data.ready();

            if blocking {
                shared_context.defer_stream(Box::pin(data.ready()));
            }

            if shared_context.get_is_hydrating() {
                shared_context.write_async(
                    id,
                    Box::pin(async move {
                        ready_fut.await;
                        value.with_untracked(|data| match &data {
                            Some(val) => match Ser::encode(val) {
                                Ok(encoded) => encoded.into_encoded_string(),
                                Err(e) => {
                                    #[cfg(feature = "tracing")]
                                    tracing::error!(
                                        "error serializing resource for \
                                         hydration: {e:?}"
                                    );
                                    #[cfg(not(feature = "tracing"))]
                                    eprintln!(
                                        "error serializing resource for \
                                         hydration: {e:?}"
                                    );
                                    String::new()
                                }
                            },
                            // The value can be taken out from under the SSR
                            // task (e.g. via `try_write_untracked`). Emit an
                            // empty payload that fails to decode on the client
                            // (so it reloads) instead of aborting the stream.
                            None => {
                                #[cfg(feature = "tracing")]
                                tracing::error!(
                                    "resource value missing while serializing \
                                     for hydration"
                                );
                                #[cfg(not(feature = "tracing"))]
                                eprintln!(
                                    "resource value missing while serializing \
                                     for hydration"
                                );
                                String::new()
                            }
                        })
                    }),
                );
            }
        }

        ArcResource {
            ser: PhantomData,
            data,
            refetch,
            #[cfg(any(debug_assertions, leptos_debuginfo))]
            defined_at: Location::caller(),
        }
    }

    /// Synchronously, reactively reads the current value of the resource and applies the function
    /// `f` to its value if it is `Some(_)`.
    #[track_caller]
    pub fn map<U>(&self, f: impl FnOnce(&T) -> U) -> Option<U>
    where
        T: Send + Sync + 'static,
    {
        self.data.try_with(|n| n.as_ref().map(f))?
    }

    /// Re-runs the async function with the current source data.
    pub fn refetch(&self) {
        *self.refetch.write() += 1;
    }
}

#[inline(always)]
#[allow(unused)]
pub(crate) fn initial_value<T, Ser>(
    id: &SerializedDataId,
    shared_context: Option<&Arc<dyn SharedContext + Send + Sync>>,
) -> Option<T>
where
    Ser: Encoder<T> + Decoder<T>,
    <Ser as Encoder<T>>::Error: Debug,
    <Ser as Decoder<T>>::Error: Debug,
    <<Ser as Decoder<T>>::Encoded as FromEncodedStr>::DecodingError: Debug,
    <Ser as Encoder<T>>::Encoded: IntoEncodedString,
    <Ser as Decoder<T>>::Encoded: FromEncodedStr,
{
    // the server only writes this data
    #[cfg(all(
        feature = "hydration",
        any(
            not(feature = "ssr"),
            all(target_family = "wasm", not(target_os = "wasi"))
        )
    ))]
    {
        use std::borrow::Borrow;

        if let Some(shared_context) = shared_context {
            let value = shared_context.read_data(id);
            if let Some(value) = value {
                let encoded =
                    match <Ser as Decoder<T>>::Encoded::from_encoded_str(&value)
                    {
                        Ok(value) => value,
                        Err(e) => {
                            #[cfg(feature = "tracing")]
                            tracing::error!("couldn't deserialize: {e:?}");
                            return None;
                        }
                    };
                let encoded = encoded.borrow();
                match Ser::decode(encoded) {
                    Ok(value) => return Some(value),
                    #[allow(unused)]
                    Err(e) => {
                        #[cfg(feature = "tracing")]
                        tracing::error!("couldn't deserialize: {e:?}");
                    }
                }
            }
        }
    }
    None
}

impl<T, E, Ser> ArcResource<Result<T, E>, Ser>
where
    Ser: Encoder<Result<T, E>> + Decoder<Result<T, E>>,
    <Ser as Encoder<Result<T, E>>>::Error: Debug,
    <Ser as Decoder<Result<T, E>>>::Error: Debug,
    <<Ser as Decoder<Result<T, E>>>::Encoded as FromEncodedStr>::DecodingError:
        Debug,
    <Ser as Encoder<Result<T, E>>>::Encoded: IntoEncodedString,
    <Ser as Decoder<Result<T, E>>>::Encoded: FromEncodedStr,
    T: Send + Sync + 'static,
    E: Send + Sync + Clone + 'static,
{
    /// Applies the given function when a resource that returns `Result<T, E>`
    /// has resolved and loaded an `Ok(_)`, rather than requiring nested `.map()`
    /// calls over the `Option<Result<_, _>>` returned by the resource.
    ///
    /// This is useful when used with features like server functions, in conjunction
    /// with `<ErrorBoundary/>` and `<Suspense/>`, when these other components are
    /// left to handle the `None` and `Err(_)` states.
    #[track_caller]
    pub fn and_then<U>(&self, f: impl FnOnce(&T) -> U) -> Option<Result<U, E>> {
        self.map(|data| data.as_ref().map(f).map_err(|e| e.clone()))
    }
}

impl<T> ArcResource<T, JsonSerdeCodec>
where
    JsonSerdeCodec: Encoder<T> + Decoder<T>,
    <JsonSerdeCodec as Encoder<T>>::Error: Debug,
    <JsonSerdeCodec as Decoder<T>>::Error: Debug,
    <<JsonSerdeCodec as Decoder<T>>::Encoded as FromEncodedStr>::DecodingError:
        Debug,
    <JsonSerdeCodec as Encoder<T>>::Encoded: IntoEncodedString,
    <JsonSerdeCodec as Decoder<T>>::Encoded: FromEncodedStr,
{
    /// Creates a new resource with the encoding [`JsonSerdeCodec`].
    ///
    /// This takes a `source` function and a `fetcher`. The resource memoizes and reactively tracks
    /// the value returned by `source`. Whenever that value changes, it will run the `fetcher` to
    /// generate a new [`Future`] to load data.
    ///
    /// On creation, if you are on the server, this will run the `fetcher` once to generate
    /// a `Future` whose value will be serialized from the server to the client. If you are on
    /// the client, the initial value will be deserialized without re-running that async task.
    #[track_caller]
    pub fn new<S, Fut>(
        source: impl SignalOrFn<Output = S> + Send + Sync + 'static,
        fetcher: impl Fn(S) -> Fut + Send + Sync + 'static,
    ) -> Self
    where
        S: PartialEq + Clone + Send + Sync + 'static,
        T: Send + Sync + 'static,
        Fut: Future<Output = T> + Send + 'static,
    {
        ArcResource::new_with_options(source, fetcher, false)
    }

    /// Creates a new blocking resource with the encoding [`JsonSerdeCodec`].
    ///
    /// This takes a `source` function and a `fetcher`. The resource memoizes and reactively tracks
    /// the value returned by `source`. Whenever that value changes, it will run the `fetcher` to
    /// generate a new [`Future`] to load data.
    ///
    /// On creation, if you are on the server, this will run the `fetcher` once to generate
    /// a `Future` whose value will be serialized from the server to the client. If you are on
    /// the client, the initial value will be deserialized without re-running that async task.
    ///
    /// Blocking resources prevent any of the HTTP response from being sent until they have loaded.
    /// This is useful if you need their data to set HTML document metadata or information that
    /// needs to appear in HTTP headers.
    #[track_caller]
    pub fn new_blocking<S, Fut>(
        source: impl SignalOrFn<Output = S> + Send + Sync + 'static,
        fetcher: impl Fn(S) -> Fut + Send + Sync + 'static,
    ) -> Self
    where
        S: PartialEq + Clone + Send + Sync + 'static,
        T: Send + Sync + 'static,
        Fut: Future<Output = T> + Send + 'static,
    {
        ArcResource::new_with_options(source, fetcher, true)
    }
}

impl<T> ArcResource<T, FromToStringCodec>
where
    FromToStringCodec: Encoder<T> + Decoder<T>,
    <FromToStringCodec as Encoder<T>>::Error: Debug, <FromToStringCodec as Decoder<T>>::Error: Debug,
    <<FromToStringCodec as Decoder<T>>::Encoded as FromEncodedStr>::DecodingError: Debug,
    <FromToStringCodec as Encoder<T>>::Encoded: IntoEncodedString,
    <FromToStringCodec as Decoder<T>>::Encoded: FromEncodedStr,
{
    /// Creates a new resource with the encoding [`FromToStringCodec`].
    ///
    /// This takes a `source` function and a `fetcher`. The resource memoizes and reactively tracks
    /// the value returned by `source`. Whenever that value changes, it will run the `fetcher` to
    /// generate a new [`Future`] to load data.
    ///
    /// On creation, if you are on the server, this will run the `fetcher` once to generate
    /// a `Future` whose value will be serialized from the server to the client. If you are on
    /// the client, the initial value will be deserialized without re-running that async task.
    pub fn new_str<S, Fut>(
        source: impl SignalOrFn<Output = S> + Send + Sync + 'static,
        fetcher: impl Fn(S) -> Fut + Send + Sync + 'static,
    ) -> Self
    where
        S: PartialEq + Clone + Send + Sync + 'static,
        T: Send + Sync + 'static,
        Fut: Future<Output = T> + Send + 'static,
    {
        ArcResource::new_with_options(source, fetcher, false)
    }

    /// Creates a new blocking resource with the encoding [`FromToStringCodec`].
    ///
    /// This takes a `source` function and a `fetcher`. The resource memoizes and reactively tracks
    /// the value returned by `source`. Whenever that value changes, it will run the `fetcher` to
    /// generate a new [`Future`] to load data.
    ///
    /// On creation, if you are on the server, this will run the `fetcher` once to generate
    /// a `Future` whose value will be serialized from the server to the client. If you are on
    /// the client, the initial value will be deserialized without re-running that async task.
    ///
    /// Blocking resources prevent any of the HTTP response from being sent until they have loaded.
    /// This is useful if you need their data to set HTML document metadata or information that
    /// needs to appear in HTTP headers.
    pub fn new_str_blocking<S, Fut>(
        source: impl SignalOrFn<Output = S> + Send + Sync + 'static,
        fetcher: impl Fn(S) -> Fut + Send + Sync + 'static,
    ) -> Self
    where
        S: PartialEq + Clone + Send + Sync + 'static,
        T: Send + Sync + 'static,
        Fut: Future<Output = T> + Send + 'static,
    {
        ArcResource::new_with_options(source, fetcher, true)
    }
}

#[cfg(feature = "serde-wasm-bindgen")]
impl<T> ArcResource<T, JsonSerdeWasmCodec>
where
    JsonSerdeWasmCodec: Encoder<T> + Decoder<T>,
    <JsonSerdeWasmCodec as Encoder<T>>::Error: Debug, <JsonSerdeWasmCodec as Decoder<T>>::Error: Debug,
    <<JsonSerdeWasmCodec as Decoder<T>>::Encoded as FromEncodedStr>::DecodingError: Debug,
    <JsonSerdeWasmCodec as Encoder<T>>::Encoded: IntoEncodedString,
    <JsonSerdeWasmCodec as Decoder<T>>::Encoded: FromEncodedStr,
{
    /// Creates a new resource with the encoding [`JsonSerdeWasmCodec`].
    ///
    /// This takes a `source` function and a `fetcher`. The resource memoizes and reactively tracks
    /// the value returned by `source`. Whenever that value changes, it will run the `fetcher` to
    /// generate a new [`Future`] to load data.
    ///
    /// On creation, if you are on the server, this will run the `fetcher` once to generate
    /// a `Future` whose value will be serialized from the server to the client. If you are on
    /// the client, the initial value will be deserialized without re-running that async task.
    #[track_caller]
    pub fn new_serde_wb<S, Fut>(
        source: impl SignalOrFn<Output = S> + Send + Sync + 'static,
        fetcher: impl Fn(S) -> Fut + Send + Sync + 'static,
    ) -> Self
    where
        S: PartialEq + Clone + Send + Sync + 'static,
        T: Send + Sync + 'static,
        Fut: Future<Output = T> + Send + 'static,
    {
        ArcResource::new_with_options(source, fetcher, false)
    }

    /// Creates a new blocking resource with the encoding [`JsonSerdeWasmCodec`].
    ///
    /// This takes a `source` function and a `fetcher`. The resource memoizes and reactively tracks
    /// the value returned by `source`. Whenever that value changes, it will run the `fetcher` to
    /// generate a new [`Future`] to load data.
    ///
    /// On creation, if you are on the server, this will run the `fetcher` once to generate
    /// a `Future` whose value will be serialized from the server to the client. If you are on
    /// the client, the initial value will be deserialized without re-running that async task.
    ///
    /// Blocking resources prevent any of the HTTP response from being sent until they have loaded.
    /// This is useful if you need their data to set HTML document metadata or information that
    /// needs to appear in HTTP headers.
    #[track_caller]
    pub fn new_serde_wb_blocking<S, Fut>(
        source: impl SignalOrFn<Output = S> + Send + Sync + 'static,
        fetcher: impl Fn(S) -> Fut + Send + Sync + 'static,
    ) -> Self
    where
        S: PartialEq + Clone + Send + Sync + 'static,
        T: Send + Sync + 'static,
        Fut: Future<Output = T> + Send + 'static,
    {
        ArcResource::new_with_options(source, fetcher, true)
    }
}
#[cfg(feature = "miniserde")]
impl<T> ArcResource<T, MiniserdeCodec>
where
    MiniserdeCodec: Encoder<T> + Decoder<T>,
    <MiniserdeCodec as Encoder<T>>::Error: Debug,
    <MiniserdeCodec as Decoder<T>>::Error: Debug,
    <<MiniserdeCodec as Decoder<T>>::Encoded as FromEncodedStr>::DecodingError:
        Debug,
    <MiniserdeCodec as Encoder<T>>::Encoded: IntoEncodedString,
    <MiniserdeCodec as Decoder<T>>::Encoded: FromEncodedStr,
{
    /// Creates a new resource with the encoding [`MiniserdeCodec`].
    ///
    /// This takes a `source` function and a `fetcher`. The resource memoizes and reactively tracks
    /// the value returned by `source`. Whenever that value changes, it will run the `fetcher` to
    /// generate a new [`Future`] to load data.
    ///
    /// On creation, if you are on the server, this will run the `fetcher` once to generate
    /// a `Future` whose value will be serialized from the server to the client. If you are on
    /// the client, the initial value will be deserialized without re-running that async task.
    #[track_caller]
    pub fn new_miniserde<S, Fut>(
        source: impl SignalOrFn<Output = S> + Send + Sync + 'static,
        fetcher: impl Fn(S) -> Fut + Send + Sync + 'static,
    ) -> Self
    where
        S: PartialEq + Clone + Send + Sync + 'static,
        T: Send + Sync + 'static,
        Fut: Future<Output = T> + Send + 'static,
    {
        ArcResource::new_with_options(source, fetcher, false)
    }

    /// Creates a new blocking resource with the encoding [`MiniserdeCodec`].
    ///
    /// This takes a `source` function and a `fetcher`. The resource memoizes and reactively tracks
    /// the value returned by `source`. Whenever that value changes, it will run the `fetcher` to
    /// generate a new [`Future`] to load data.
    ///
    /// On creation, if you are on the server, this will run the `fetcher` once to generate
    /// a `Future` whose value will be serialized from the server to the client. If you are on
    /// the client, the initial value will be deserialized without re-running that async task.
    ///
    /// Blocking resources prevent any of the HTTP response from being sent until they have loaded.
    /// This is useful if you need their data to set HTML document metadata or information that
    /// needs to appear in HTTP headers.
    #[track_caller]
    pub fn new_miniserde_blocking<S, Fut>(
        source: impl SignalOrFn<Output = S> + Send + Sync + 'static,
        fetcher: impl Fn(S) -> Fut + Send + Sync + 'static,
    ) -> Self
    where
        S: PartialEq + Clone + Send + Sync + 'static,
        T: Send + Sync + 'static,
        Fut: Future<Output = T> + Send + 'static,
    {
        ArcResource::new_with_options(source, fetcher, true)
    }
}

#[cfg(feature = "serde-lite")]
impl<T> ArcResource<T, SerdeLite<JsonSerdeCodec>>
where
    SerdeLite<JsonSerdeCodec>: Encoder<T> + Decoder<T>,
    <SerdeLite<JsonSerdeCodec> as Encoder<T>>::Error: Debug, <SerdeLite<JsonSerdeCodec> as Decoder<T>>::Error: Debug,
    <<SerdeLite<JsonSerdeCodec> as Decoder<T>>::Encoded as FromEncodedStr>::DecodingError: Debug,
    <SerdeLite<JsonSerdeCodec> as Encoder<T>>::Encoded: IntoEncodedString,
    <SerdeLite<JsonSerdeCodec> as Decoder<T>>::Encoded: FromEncodedStr,
{
    /// Creates a new resource with the encoding [`SerdeLite`].
    ///
    /// This takes a `source` function and a `fetcher`. The resource memoizes and reactively tracks
    /// the value returned by `source`. Whenever that value changes, it will run the `fetcher` to
    /// generate a new [`Future`] to load data.
    ///
    /// On creation, if you are on the server, this will run the `fetcher` once to generate
    /// a `Future` whose value will be serialized from the server to the client. If you are on
    /// the client, the initial value will be deserialized without re-running that async task.
    #[track_caller]
    pub fn new_serde_lite<S, Fut>(
        source: impl SignalOrFn<Output = S> + Send + Sync + 'static,
        fetcher: impl Fn(S) -> Fut + Send + Sync + 'static,
    ) -> Self
    where
        S: PartialEq + Clone + Send + Sync + 'static,
        T: Send + Sync + 'static,
        Fut: Future<Output = T> + Send + 'static,
    {
        ArcResource::new_with_options(source, fetcher, false)
    }

    /// Creates a new blocking resource with the encoding [`SerdeLite`].
    ///
    /// This takes a `source` function and a `fetcher`. The resource memoizes and reactively tracks
    /// the value returned by `source`. Whenever that value changes, it will run the `fetcher` to
    /// generate a new [`Future`] to load data.
    ///
    /// On creation, if you are on the server, this will run the `fetcher` once to generate
    /// a `Future` whose value will be serialized from the server to the client. If you are on
    /// the client, the initial value will be deserialized without re-running that async task.
    ///
    /// Blocking resources prevent any of the HTTP response from being sent until they have loaded.
    /// This is useful if you need their data to set HTML document metadata or information that
    /// needs to appear in HTTP headers.
    #[track_caller]
    pub fn new_serde_lite_blocking<S, Fut>(
        source: impl SignalOrFn<Output = S> + Send + Sync + 'static,
        fetcher: impl Fn(S) -> Fut + Send + Sync + 'static,
    ) -> Self
    where
        S: PartialEq + Clone + Send + Sync + 'static,
        T: Send + Sync + 'static,
        Fut: Future<Output = T> + Send + 'static,
    {
        ArcResource::new_with_options(source, fetcher, true)
    }
}

#[cfg(feature = "rkyv")]
#[cfg_attr(docsrs, doc(cfg(feature = "rkyv")))]
impl<T> ArcResource<T, RkyvCodec>
where
    RkyvCodec: Encoder<T> + Decoder<T>,
    <RkyvCodec as Encoder<T>>::Error: Debug,
    <RkyvCodec as Decoder<T>>::Error: Debug,
    <<RkyvCodec as Decoder<T>>::Encoded as FromEncodedStr>::DecodingError:
        Debug,
    <RkyvCodec as Encoder<T>>::Encoded: IntoEncodedString,
    <RkyvCodec as Decoder<T>>::Encoded: FromEncodedStr,
{
    /// Creates a new resource with the encoding [`RkyvCodec`].
    ///
    /// This takes a `source` function and a `fetcher`. The resource memoizes and reactively tracks
    /// the value returned by `source`. Whenever that value changes, it will run the `fetcher` to
    /// generate a new [`Future`] to load data.
    ///
    /// On creation, if you are on the server, this will run the `fetcher` once to generate
    /// a `Future` whose value will be serialized from the server to the client. If you are on
    /// the client, the initial value will be deserialized without re-running that async task.
    #[track_caller]
    pub fn new_rkyv<S, Fut>(
        source: impl SignalOrFn<Output = S> + Send + Sync + 'static,
        fetcher: impl Fn(S) -> Fut + Send + Sync + 'static,
    ) -> Self
    where
        S: PartialEq + Clone + Send + Sync + 'static,
        T: Send + Sync + 'static,
        Fut: Future<Output = T> + Send + 'static,
    {
        ArcResource::new_with_options(source, fetcher, false)
    }

    /// Creates a new blocking resource with the encoding [`RkyvCodec`].
    ///
    /// This takes a `source` function and a `fetcher`. The resource memoizes and reactively tracks
    /// the value returned by `source`. Whenever that value changes, it will run the `fetcher` to
    /// generate a new [`Future`] to load data.
    ///
    /// On creation, if you are on the server, this will run the `fetcher` once to generate
    /// a `Future` whose value will be serialized from the server to the client. If you are on
    /// the client, the initial value will be deserialized without re-running that async task.
    ///
    /// Blocking resources prevent any of the HTTP response from being sent until they have loaded.
    /// This is useful if you need their data to set HTML document metadata or information that
    /// needs to appear in HTTP headers.
    #[track_caller]
    pub fn new_rkyv_blocking<S, Fut>(
        source: impl SignalOrFn<Output = S> + Send + Sync + 'static,
        fetcher: impl Fn(S) -> Fut + Send + Sync + 'static,
    ) -> Self
    where
        S: PartialEq + Clone + Send + Sync + 'static,
        T: Send + Sync + 'static,
        Fut: Future<Output = T> + Send + 'static,
    {
        ArcResource::new_with_options(source, fetcher, true)
    }
}

impl<T, Ser> IntoFuture for ArcResource<T, Ser>
where
    T: Clone + 'static,
{
    type Output = T;
    type IntoFuture = AsyncDerivedFuture<T>;

    fn into_future(self) -> Self::IntoFuture {
        self.data.into_future()
    }
}

impl<T, Ser> ArcResource<T, Ser>
where
    T: 'static,
{
    /// Returns a new [`Future`] that is ready when the resource has loaded, and accesses its inner
    /// value by reference.
    pub fn by_ref(&self) -> AsyncDerivedRefFuture<T> {
        self.data.by_ref()
    }
}

/// An asynchronous resource.
///
/// Resources allow asynchronously loading data and serializing it from the server to the client,
/// so that it loads on the server, and is then deserialized on the client. This improves
/// performance by beginning data loading on the server when the request is made, rather than
/// beginning it on the client after WASM has been loaded.
///
/// You can access the value of the resource either synchronously using `.get()` or asynchronously
/// using `.await`.
pub struct Resource<T, Ser = JsonSerdeCodec>
where
    T: Send + Sync + 'static,
{
    ser: PhantomData<Ser>,
    data: AsyncDerived<T>,
    refetch: RwSignal<usize>,
    #[cfg(any(debug_assertions, leptos_debuginfo))]
    defined_at: &'static Location<'static>,
}

impl<T, Ser> Debug for Resource<T, Ser>
where
    T: Send + Sync + 'static,
{
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut d = f.debug_struct("ArcResource");
        d.field("ser", &self.ser).field("data", &self.data);
        #[cfg(any(debug_assertions, leptos_debuginfo))]
        d.field("defined_at", self.defined_at);
        d.finish_non_exhaustive()
    }
}

impl<T, Ser> DefinedAt for Resource<T, Ser>
where
    T: Send + Sync + 'static,
{
    fn defined_at(&self) -> Option<&'static Location<'static>> {
        #[cfg(any(debug_assertions, leptos_debuginfo))]
        {
            Some(self.defined_at)
        }
        #[cfg(not(any(debug_assertions, leptos_debuginfo)))]
        {
            None
        }
    }
}

impl<T: Send + Sync + 'static, Ser> Copy for Resource<T, Ser> {}

impl<T: Send + Sync + 'static, Ser> Clone for Resource<T, Ser> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T, Ser> Deref for Resource<T, Ser>
where
    T: Send + Sync + 'static,
{
    type Target = AsyncDerived<T>;

    fn deref(&self) -> &Self::Target {
        &self.data
    }
}

impl<T, Ser> Track for Resource<T, Ser>
where
    T: Send + Sync + 'static,
{
    fn track(&self) {
        self.data.track();
    }
}

impl<T, Ser> Notify for Resource<T, Ser>
where
    T: Send + Sync + 'static,
{
    fn notify(&self) {
        self.data.notify()
    }
}

impl<T, Ser> Write for Resource<T, Ser>
where
    T: Send + Sync + 'static,
{
    type Value = Option<T>;

    fn try_write(&self) -> Option<impl UntrackableGuard<Target = Self::Value>> {
        self.data.try_write()
    }

    fn try_write_untracked(
        &self,
    ) -> Option<impl DerefMut<Target = Self::Value>> {
        self.data.try_write_untracked()
    }
}

impl<T, Ser> ReadUntracked for Resource<T, Ser>
where
    T: Send + Sync + 'static,
{
    type Value = <AsyncDerived<T> as ReadUntracked>::Value;

    #[track_caller]
    fn try_read_untracked(&self) -> Option<Self::Value> {
        #[cfg(all(feature = "hydration", debug_assertions))]
        {
            use reactive_graph::{
                computed::suspense::SuspenseContext, effect::in_effect_scope,
                owner::use_context,
            };
            if !in_effect_scope()
                && !in_resource_source_signal()
                && use_context::<SuspenseContext>().is_none()
            {
                let location = std::panic::Location::caller();
                reactive_graph::log_warning(format_args!(
                    "At {location}, you are reading a resource in `hydrate` \
                     mode outside a <Suspense/> or <Transition/> or effect. \
                     This can cause hydration mismatch errors and loses out \
                     on a significant performance optimization. To fix this \
                     issue, you can either: \n1. Wrap the place where you \
                     read the resource in a <Suspense/> or <Transition/> \
                     component, or \n2. Switch to using LocalResource::new(), \
                     which will wait to load the resource until the app is \
                     hydrated on the client side. (This will have worse \
                     performance in most cases.)",
                ));
            }
        }
        self.data.try_read_untracked()
    }
}

impl<T> Resource<T, FromToStringCodec>
where
    FromToStringCodec: Encoder<T> + Decoder<T>,
    <FromToStringCodec as Encoder<T>>::Error: Debug, <FromToStringCodec as Decoder<T>>::Error: Debug,
    <<FromToStringCodec as Decoder<T>>::Encoded as FromEncodedStr>::DecodingError: Debug,
    <FromToStringCodec as Encoder<T>>::Encoded: IntoEncodedString,
    <FromToStringCodec as Decoder<T>>::Encoded: FromEncodedStr,
    T: Send + Sync,
{
    /// Creates a new resource with the encoding [`FromToStringCodec`].
    ///
    /// This takes a `source` function and a `fetcher`. The resource memoizes and reactively tracks
    /// the value returned by `source`. Whenever that value changes, it will run the `fetcher` to
    /// generate a new [`Future`] to load data.
    ///
    /// On creation, if you are on the server, this will run the `fetcher` once to generate
    /// a `Future` whose value will be serialized from the server to the client. If you are on
    /// the client, the initial value will be deserialized without re-running that async task.
    #[track_caller]
    pub fn new_str<S, Fut>(
        source: impl SignalOrFn<Output = S> + Send + Sync + 'static,
        fetcher: impl Fn(S) -> Fut + Send + Sync + 'static,
    ) -> Self
    where
        S: PartialEq + Clone + Send + Sync + 'static,
        T: Send + Sync + 'static,
        Fut: Future<Output = T> + Send + 'static,
    {
        Resource::new_with_options(source, fetcher, false)
    }

    /// Creates a new blocking resource with the encoding [`FromToStringCodec`].
    ///
    /// This takes a `source` function and a `fetcher`. The resource memoizes and reactively tracks
    /// the value returned by `source`. Whenever that value changes, it will run the `fetcher` to
    /// generate a new [`Future`] to load data.
    ///
    /// On creation, if you are on the server, this will run the `fetcher` once to generate
    /// a `Future` whose value will be serialized from the server to the client. If you are on
    /// the client, the initial value will be deserialized without re-running that async task.
    ///
    /// Blocking resources prevent any of the HTTP response from being sent until they have loaded.
    /// This is useful if you need their data to set HTML document metadata or information that
    /// needs to appear in HTTP headers.
    #[track_caller]
    pub fn new_str_blocking<S, Fut>(
        source: impl SignalOrFn<Output = S> + Send + Sync + 'static,
        fetcher: impl Fn(S) -> Fut + Send + Sync + 'static,
    ) -> Self
    where
        S: PartialEq + Clone + Send + Sync + 'static,
        T: Send + Sync + 'static,
        Fut: Future<Output = T> + Send + 'static,
    {
        Resource::new_with_options(source, fetcher, true)
    }
}

impl<T> Resource<T, JsonSerdeCodec>
where
    JsonSerdeCodec: Encoder<T> + Decoder<T>,
    <JsonSerdeCodec as Encoder<T>>::Error: Debug,
    <JsonSerdeCodec as Decoder<T>>::Error: Debug,
    <<JsonSerdeCodec as Decoder<T>>::Encoded as FromEncodedStr>::DecodingError:
        Debug,
    <JsonSerdeCodec as Encoder<T>>::Encoded: IntoEncodedString,
    <JsonSerdeCodec as Decoder<T>>::Encoded: FromEncodedStr,
    T: Send + Sync,
{
    /// Creates a new resource with the encoding [`JsonSerdeCodec`].
    ///
    /// This takes a `source` function and a `fetcher`. The resource memoizes and reactively tracks
    /// the value returned by `source`. Whenever that value changes, it will run the `fetcher` to
    /// generate a new [`Future`] to load data.
    ///
    /// On creation, if you are on the server, this will run the `fetcher` once to generate
    /// a `Future` whose value will be serialized from the server to the client. If you are on
    /// the client, the initial value will be deserialized without re-running that async task.
    #[track_caller]
    pub fn new<S, Fut>(
        source: impl SignalOrFn<Output = S> + Send + Sync + 'static,
        fetcher: impl Fn(S) -> Fut + Send + Sync + 'static,
    ) -> Self
    where
        S: PartialEq + Clone + Send + Sync + 'static,
        T: Send + Sync + 'static,
        Fut: Future<Output = T> + Send + 'static,
    {
        Resource::new_with_options(source, fetcher, false)
    }

    /// Creates a new blocking resource with the encoding [`JsonSerdeCodec`].
    ///
    /// This takes a `source` function and a `fetcher`. The resource memoizes and reactively tracks
    /// the value returned by `source`. Whenever that value changes, it will run the `fetcher` to
    /// generate a new [`Future`] to load data.
    ///
    /// On creation, if you are on the server, this will run the `fetcher` once to generate
    /// a `Future` whose value will be serialized from the server to the client. If you are on
    /// the client, the initial value will be deserialized without re-running that async task.
    ///
    /// Blocking resources prevent any of the HTTP response from being sent until they have loaded.
    /// This is useful if you need their data to set HTML document metadata or information that
    /// needs to appear in HTTP headers.
    #[track_caller]
    pub fn new_blocking<S, Fut>(
        source: impl SignalOrFn<Output = S> + Send + Sync + 'static,
        fetcher: impl Fn(S) -> Fut + Send + Sync + 'static,
    ) -> Self
    where
        S: PartialEq + Clone + Send + Sync + 'static,
        T: Send + Sync + 'static,
        Fut: Future<Output = T> + Send + 'static,
    {
        Resource::new_with_options(source, fetcher, true)
    }
}

#[cfg(feature = "serde-wasm-bindgen")]
#[cfg_attr(docsrs, doc(cfg(feature = "serde-wasm-bindgen")))]
impl<T> Resource<T, JsonSerdeWasmCodec>
where
    JsonSerdeWasmCodec: Encoder<T> + Decoder<T>,
    <JsonSerdeWasmCodec as Encoder<T>>::Error: Debug, <JsonSerdeWasmCodec as Decoder<T>>::Error: Debug,
    <<JsonSerdeWasmCodec as Decoder<T>>::Encoded as FromEncodedStr>::DecodingError: Debug,
    <JsonSerdeWasmCodec as Encoder<T>>::Encoded: IntoEncodedString,
    <JsonSerdeWasmCodec as Decoder<T>>::Encoded: FromEncodedStr,
    T: Send + Sync,
{
    /// Creates a new resource with the encoding [`JsonSerdeWasmCodec`].
    ///
    /// This takes a `source` function and a `fetcher`. The resource memoizes and reactively tracks
    /// the value returned by `source`. Whenever that value changes, it will run the `fetcher` to
    /// generate a new [`Future`] to load data.
    ///
    /// On creation, if you are on the server, this will run the `fetcher` once to generate
    /// a `Future` whose value will be serialized from the server to the client. If you are on
    /// the client, the initial value will be deserialized without re-running that async task.
    pub fn new_serde_wb<S, Fut>(
        source: impl SignalOrFn<Output = S> + Send + Sync + 'static,
        fetcher: impl Fn(S) -> Fut + Send + Sync + 'static,
    ) -> Self
    where
        S: PartialEq + Clone + Send + Sync + 'static,
        T: Send + Sync + 'static,
        Fut: Future<Output = T> + Send + 'static,
    {
        Resource::new_with_options(source, fetcher, false)
    }

    /// Creates a new blocking resource with the encoding [`JsonSerdeWasmCodec`].
    ///
    /// This takes a `source` function and a `fetcher`. The resource memoizes and reactively tracks
    /// the value returned by `source`. Whenever that value changes, it will run the `fetcher` to
    /// generate a new [`Future`] to load data.
    ///
    /// On creation, if you are on the server, this will run the `fetcher` once to generate
    /// a `Future` whose value will be serialized from the server to the client. If you are on
    /// the client, the initial value will be deserialized without re-running that async task.
    ///
    /// Blocking resources prevent any of the HTTP response from being sent until they have loaded.
    /// This is useful if you need their data to set HTML document metadata or information that
    /// needs to appear in HTTP headers.
    pub fn new_serde_wb_blocking<S, Fut>(
        source: impl SignalOrFn<Output = S> + Send + Sync + 'static,
        fetcher: impl Fn(S) -> Fut + Send + Sync + 'static,
    ) -> Self
    where
        S: PartialEq + Clone + Send + Sync + 'static,
        T: Send + Sync + 'static,
        Fut: Future<Output = T> + Send + 'static,
    {
        Resource::new_with_options(source, fetcher, true)
    }
}

#[cfg(feature = "miniserde")]
#[cfg_attr(docsrs, doc(cfg(feature = "miniserde")))]
impl<T> Resource<T, MiniserdeCodec>
where
    MiniserdeCodec: Encoder<T> + Decoder<T>,
    <MiniserdeCodec as Encoder<T>>::Error: Debug,
    <MiniserdeCodec as Decoder<T>>::Error: Debug,
    <<MiniserdeCodec as Decoder<T>>::Encoded as FromEncodedStr>::DecodingError:
        Debug,
    <MiniserdeCodec as Encoder<T>>::Encoded: IntoEncodedString,
    <MiniserdeCodec as Decoder<T>>::Encoded: FromEncodedStr,
    T: Send + Sync,
{
    /// Creates a new resource with the encoding [`MiniserdeCodec`].
    ///
    /// This takes a `source` function and a `fetcher`. The resource memoizes and reactively tracks
    /// the value returned by `source`. Whenever that value changes, it will run the `fetcher` to
    /// generate a new [`Future`] to load data.
    ///
    /// On creation, if you are on the server, this will run the `fetcher` once to generate
    /// a `Future` whose value will be serialized from the server to the client. If you are on
    /// the client, the initial value will be deserialized without re-running that async task.
    pub fn new_miniserde<S, Fut>(
        source: impl SignalOrFn<Output = S> + Send + Sync + 'static,
        fetcher: impl Fn(S) -> Fut + Send + Sync + 'static,
    ) -> Self
    where
        S: PartialEq + Clone + Send + Sync + 'static,
        T: Send + Sync + 'static,
        Fut: Future<Output = T> + Send + 'static,
    {
        Resource::new_with_options(source, fetcher, false)
    }

    /// Creates a new blocking resource with the encoding [`MiniserdeCodec`].
    ///
    /// This takes a `source` function and a `fetcher`. The resource memoizes and reactively tracks
    /// the value returned by `source`. Whenever that value changes, it will run the `fetcher` to
    /// generate a new [`Future`] to load data.
    ///
    /// On creation, if you are on the server, this will run the `fetcher` once to generate
    /// a `Future` whose value will be serialized from the server to the client. If you are on
    /// the client, the initial value will be deserialized without re-running that async task.
    ///
    /// Blocking resources prevent any of the HTTP response from being sent until they have loaded.
    /// This is useful if you need their data to set HTML document metadata or information that
    /// needs to appear in HTTP headers.
    pub fn new_miniserde_blocking<S, Fut>(
        source: impl SignalOrFn<Output = S> + Send + Sync + 'static,
        fetcher: impl Fn(S) -> Fut + Send + Sync + 'static,
    ) -> Self
    where
        S: PartialEq + Clone + Send + Sync + 'static,
        T: Send + Sync + 'static,
        Fut: Future<Output = T> + Send + 'static,
    {
        Resource::new_with_options(source, fetcher, true)
    }
}

#[cfg(feature = "serde-lite")]
#[cfg_attr(docsrs, doc(cfg(feature = "serde-lite")))]
impl<T> Resource<T, SerdeLite<JsonSerdeCodec>>
where
    SerdeLite<JsonSerdeCodec>: Encoder<T> + Decoder<T>,
    <SerdeLite<JsonSerdeCodec> as Encoder<T>>::Error: Debug, <SerdeLite<JsonSerdeCodec> as Decoder<T>>::Error: Debug,
    <<SerdeLite<JsonSerdeCodec> as Decoder<T>>::Encoded as FromEncodedStr>::DecodingError:
        Debug,
    <SerdeLite<JsonSerdeCodec> as Encoder<T>>::Encoded: IntoEncodedString,
    <SerdeLite<JsonSerdeCodec> as Decoder<T>>::Encoded: FromEncodedStr,
    T: Send + Sync,
{
    /// Creates a new resource with the encoding [`SerdeLite`].
    ///
    /// This takes a `source` function and a `fetcher`. The resource memoizes and reactively tracks
    /// the value returned by `source`. Whenever that value changes, it will run the `fetcher` to
    /// generate a new [`Future`] to load data.
    ///
    /// On creation, if you are on the server, this will run the `fetcher` once to generate
    /// a `Future` whose value will be serialized from the server to the client. If you are on
    /// the client, the initial value will be deserialized without re-running that async task.
    pub fn new_serde_lite<S, Fut>(
        source: impl SignalOrFn<Output = S> + Send + Sync + 'static,
        fetcher: impl Fn(S) -> Fut + Send + Sync + 'static,
    ) -> Self
    where
        S: PartialEq + Clone + Send + Sync + 'static,
        T: Send + Sync + 'static,
        Fut: Future<Output = T> + Send + 'static,
    {
        Resource::new_with_options(source, fetcher, false)
    }

    /// Creates a new blocking resource with the encoding [`SerdeLite`].
    ///
    /// This takes a `source` function and a `fetcher`. The resource memoizes and reactively tracks
    /// the value returned by `source`. Whenever that value changes, it will run the `fetcher` to
    /// generate a new [`Future`] to load data.
    ///
    /// On creation, if you are on the server, this will run the `fetcher` once to generate
    /// a `Future` whose value will be serialized from the server to the client. If you are on
    /// the client, the initial value will be deserialized without re-running that async task.
    ///
    /// Blocking resources prevent any of the HTTP response from being sent until they have loaded.
    /// This is useful if you need their data to set HTML document metadata or information that
    /// needs to appear in HTTP headers.
    pub fn new_serde_lite_blocking<S, Fut>(
        source: impl SignalOrFn<Output = S> + Send + Sync + 'static,
        fetcher: impl Fn(S) -> Fut + Send + Sync + 'static,
    ) -> Self
    where
        S: PartialEq + Clone + Send + Sync + 'static,
        T: Send + Sync + 'static,
        Fut: Future<Output = T> + Send + 'static,
    {
        Resource::new_with_options(source, fetcher, true)
    }
}

#[cfg(feature = "rkyv")]
#[cfg_attr(docsrs, doc(cfg(feature = "rkyv")))]
impl<T> Resource<T, RkyvCodec>
where
    RkyvCodec: Encoder<T> + Decoder<T>,
    <RkyvCodec as Encoder<T>>::Error: Debug,
    <RkyvCodec as Decoder<T>>::Error: Debug,
    <<RkyvCodec as Decoder<T>>::Encoded as FromEncodedStr>::DecodingError:
        Debug,
    <RkyvCodec as Encoder<T>>::Encoded: IntoEncodedString,
    <RkyvCodec as Decoder<T>>::Encoded: FromEncodedStr,
    T: Send + Sync,
{
    /// Creates a new resource with the encoding [`RkyvCodec`].
    ///
    /// This takes a `source` function and a `fetcher`. The resource memoizes and reactively tracks
    /// the value returned by `source`. Whenever that value changes, it will run the `fetcher` to
    /// generate a new [`Future`] to load data.
    ///
    /// On creation, if you are on the server, this will run the `fetcher` once to generate
    /// a `Future` whose value will be serialized from the server to the client. If you are on
    /// the client, the initial value will be deserialized without re-running that async task.
    pub fn new_rkyv<S, Fut>(
        source: impl SignalOrFn<Output = S> + Send + Sync + 'static,
        fetcher: impl Fn(S) -> Fut + Send + Sync + 'static,
    ) -> Self
    where
        S: PartialEq + Clone + Send + Sync + 'static,
        T: Send + Sync + 'static,
        Fut: Future<Output = T> + Send + 'static,
    {
        Resource::new_with_options(source, fetcher, false)
    }

    /// Creates a new blocking resource with the encoding [`RkyvCodec`].
    ///
    /// This takes a `source` function and a `fetcher`. The resource memoizes and reactively tracks
    /// the value returned by `source`. Whenever that value changes, it will run the `fetcher` to
    /// generate a new [`Future`] to load data.
    ///
    /// On creation, if you are on the server, this will run the `fetcher` once to generate
    /// a `Future` whose value will be serialized from the server to the client. If you are on
    /// the client, the initial value will be deserialized without re-running that async task.
    ///
    /// Blocking resources prevent any of the HTTP response from being sent until they have loaded.
    /// This is useful if you need their data to set HTML document metadata or information that
    /// needs to appear in HTTP headers.
    pub fn new_rkyv_blocking<S, Fut>(
        source: impl SignalOrFn<Output = S> + Send + Sync + 'static,
        fetcher: impl Fn(S) -> Fut + Send + Sync + 'static,
    ) -> Self
    where
        S: PartialEq + Clone + Send + Sync + 'static,
        T: Send + Sync + 'static,
        Fut: Future<Output = T> + Send + 'static,
    {
        Resource::new_with_options(source, fetcher, true)
    }
}

impl<T, Ser> Resource<T, Ser>
where
    Ser: Encoder<T> + Decoder<T>,
    <Ser as Encoder<T>>::Error: Debug,
    <Ser as Decoder<T>>::Error: Debug,
    <<Ser as Decoder<T>>::Encoded as FromEncodedStr>::DecodingError: Debug,
    <Ser as Encoder<T>>::Encoded: IntoEncodedString,
    <Ser as Decoder<T>>::Encoded: FromEncodedStr,
    T: Send + Sync,
{
    /// Creates a new resource with the encoding `Ser`.
    ///
    /// This takes a `source` function and a `fetcher`. The resource memoizes and reactively tracks
    /// the value returned by `source`. Whenever that value changes, it will run the `fetcher` to
    /// generate a new [`Future`] to load data.
    ///
    /// On creation, if you are on the server, this will run the `fetcher` once to generate
    /// a `Future` whose value will be serialized from the server to the client. If you are on
    /// the client, the initial value will be deserialized without re-running that async task.
    ///
    /// If `blocking` is `true`, this is a blocking resource.
    ///
    /// Blocking resources prevent any of the HTTP response from being sent until they have loaded.
    /// This is useful if you need their data to set HTML document metadata or information that
    /// needs to appear in HTTP headers.
    #[track_caller]
    pub fn new_with_options<S, Fut>(
        source: impl SignalOrFn<Output = S> + Send + Sync + 'static,
        fetcher: impl Fn(S) -> Fut + Send + Sync + 'static,
        blocking: bool,
    ) -> Resource<T, Ser>
    where
        S: Send + Sync + Clone + PartialEq + 'static,
        T: Send + Sync + 'static,
        Fut: Future<Output = T> + Send + 'static,
    {
        let ArcResource { data, refetch, .. }: ArcResource<T, Ser> =
            ArcResource::new_with_options(source, fetcher, blocking);
        Resource {
            ser: PhantomData,
            data: data.into(),
            refetch: refetch.into(),
            #[cfg(any(debug_assertions, leptos_debuginfo))]
            defined_at: Location::caller(),
        }
    }

    /// Synchronously, reactively reads the current value of the resource and applies the function
    /// `f` to its value if it is `Some(_)`.
    pub fn map<U>(&self, f: impl FnOnce(&T) -> U) -> Option<U> {
        self.data
            .try_with(|n| n.as_ref().map(|n| Some(f(n))))?
            .flatten()
    }

    /// Re-runs the async function with the current source data.
    pub fn refetch(&self) {
        self.refetch.try_update(|n| *n += 1);
    }
}

impl<T, E, Ser> Resource<Result<T, E>, Ser>
where
    Ser: Encoder<Result<T, E>> + Decoder<Result<T, E>>,
    <Ser as Encoder<Result<T, E>>>::Error: Debug,
    <Ser as Decoder<Result<T, E>>>::Error: Debug,
    <<Ser as Decoder<Result<T, E>>>::Encoded as FromEncodedStr>::DecodingError:
        Debug,
    <Ser as Encoder<Result<T, E>>>::Encoded: IntoEncodedString,
    <Ser as Decoder<Result<T, E>>>::Encoded: FromEncodedStr,
    T: Send + Sync,
    E: Send + Sync + Clone,
{
    /// Applies the given function when a resource that returns `Result<T, E>`
    /// has resolved and loaded an `Ok(_)`, rather than requiring nested `.map()`
    /// calls over the `Option<Result<_, _>>` returned by the resource.
    ///
    /// This is useful when used with features like server functions, in conjunction
    /// with `<ErrorBoundary/>` and `<Suspense/>`, when these other components are
    /// left to handle the `None` and `Err(_)` states.
    #[track_caller]
    pub fn and_then<U>(&self, f: impl FnOnce(&T) -> U) -> Option<Result<U, E>> {
        self.map(|data| data.as_ref().map(f).map_err(|e| e.clone()))
    }
}

impl<T, Ser> IntoFuture for Resource<T, Ser>
where
    T: Clone + Send + Sync + 'static,
{
    type Output = T;
    type IntoFuture = AsyncDerivedFuture<T>;

    #[track_caller]
    fn into_future(self) -> Self::IntoFuture {
        self.data.into_future()
    }
}

impl<T, Ser> Resource<T, Ser>
where
    T: Send + Sync + 'static,
{
    /// Returns a new [`Future`] that is ready when the resource has loaded, and accesses its inner
    /// value by reference.
    pub fn by_ref(&self) -> AsyncDerivedRefFuture<T> {
        self.data.by_ref()
    }
}

#[cfg(test)]
mod suppress_resource_load_tests {
    use super::{
        SuppressResourceLoad, suppressing_resource_load, suppression_scope,
    };

    fn suppressing() -> bool {
        suppressing_resource_load(&suppression_scope())
    }

    #[test]
    fn nested_guards_suppress_until_outermost_drops() {
        assert!(!suppressing());

        let outer = SuppressResourceLoad::new();
        assert!(suppressing());
        let captured = suppression_scope();

        {
            let _inner = SuppressResourceLoad::new();
            assert!(suppressing());
        }
        // The inner guard has dropped, but the outer one is still alive, so
        // suppression must remain active. (With the previous boolean flag this
        // assertion failed: the inner drop cleared it.)
        assert!(
            suppressing(),
            "suppression cleared while an outer guard was still alive"
        );
        assert!(suppressing_resource_load(&captured));

        drop(outer);
        assert!(!suppressing());
        // a scope captured earlier closes with the outermost guard
        assert!(!suppressing_resource_load(&captured));
    }
}
