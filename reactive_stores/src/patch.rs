use crate::{
    KeyMap, KeyedAccess, KeyedIterable, KeyedSubfield, StoreField,
    path::StorePath,
};
use indexmap::IndexMap;
use itertools::{EitherOrBoth, Itertools};
use reactive_graph::{
    signal::ArcTrigger,
    traits::{Notify, UntrackableGuard},
};
use std::{
    borrow::Cow,
    collections::{BTreeMap, HashMap},
    fmt::Debug,
    hash::Hash,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV4, SocketAddrV6},
    num::{
        NonZeroI8, NonZeroI16, NonZeroI32, NonZeroI64, NonZeroI128,
        NonZeroIsize, NonZeroU8, NonZeroU16, NonZeroU32, NonZeroU64,
        NonZeroU128, NonZeroUsize,
    },
    rc::Rc,
    sync::Arc,
};

/// Allows updating a store or field in place with a new value.
pub trait Patch {
    /// The type of the new value.
    type Value;

    /// Patches a store or field with a new value, only notifying fields that have changed.
    fn patch(&self, new: Self::Value);
}

impl<T> Patch for T
where
    T: StoreField,
    T::Value: PatchField,
{
    type Value = T::Value;

    fn patch(&self, new: Self::Value) {
        let path = self.path().into_iter().collect::<StorePath>();
        let keys = self.keys();

        let mut notifications = PatchNotifications::default();
        if let Some(mut writer) = self.writer() {
            // don't track the writer for the whole store
            writer.untrack();
            let mut notify = |path: &StorePath, kind: PatchNotification| {
                notifications.record(self, path, kind);
            };
            writer.patch_field(new, &path, &mut notify, keys.as_ref());
        }
        notifications.notify();
    }
}

impl<Inner, Prev, K, T> KeyedSubfield<Inner, Prev, K, T>
where
    Self: Clone,
    T: KeyedIterable,
    for<'a> &'a T: IntoIterator<Item = <T as KeyedIterable>::IterItem<'a>>,
    Self: StoreField<Value = T>,
    <Self as StoreField>::Value: PatchFieldKeyed<K>,
    Inner: StoreField<Value = Prev>,
    T: PatchFieldKeyed<K>,
    K: Clone + Debug + Send + Sync + PartialEq + Eq + Hash + 'static,
    Prev: 'static,
{
    /// This implements a custom, keyed patch for keyed subfields.
    ///
    /// It is used in the same way as the [`Patch`] trait, but uses a keyed data diff for
    /// data structures that implement [`PatchFieldKeyed`].
    pub fn patch(&self, new: T) {
        let path = self.path().into_iter().collect::<StorePath>();
        let keys = self.keys();

        let mut notifications = PatchNotifications::default();
        let structure_changed = if let Some(mut writer) = self.writer() {
            // don't track the writer for the whole store
            writer.untrack();
            let mut notify = |path: &StorePath, kind: PatchNotification| {
                notifications.record(self, path, kind);
            };
            writer.patch_field_keyed(
                new,
                &mut notify,
                keys.as_ref(),
                self.key_fn,
                |key| self.path_at_key(&path, key),
            )
        } else {
            false
        };

        if structure_changed {
            notifications.record(self, &path, PatchNotification::Structure);
        }
        notifications.notify();

        self.update_keys();
    }
}

/// What part of a field changed while being patched.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PatchNotification {
    /// The value of this field changed.
    Value,
    /// This field is a keyed collection, and only its structure changed
    /// (i.e., items were added, removed, or reordered).
    ///
    /// This does not notify the items in the cntainer.
    Structure,
}

/// The callback used to report which fields changed during a patch.
pub type PatchNotify<'a> = dyn FnMut(&StorePath, PatchNotification) + 'a;

#[derive(Default)]
struct PatchNotifications {
    collections: Vec<ArcTrigger>,
    collection_ancestors: Vec<ArcTrigger>,
    values: Vec<ArcTrigger>,
}

impl PatchNotifications {
    fn record<S>(
        &mut self,
        field: &S,
        path: &StorePath,
        kind: PatchNotification,
    ) where
        S: StoreField,
    {
        match kind {
            PatchNotification::Value => {
                self.values.extend(field.triggers_for_path(path.to_owned()));
            }
            PatchNotification::Structure => {
                // Only notify `children` (not `this`) at the collection path, so that
                // individual keyed items — which track `this` on all ancestor paths —
                // are not spuriously notified when only the collection order has changed.
                let mut path = path.to_owned();
                self.collections
                    .push(field.get_trigger(path.clone()).children);
                while !path.is_empty() {
                    path.pop();
                    self.collection_ancestors
                        .push(field.get_trigger(path.clone()).children);
                }
            }
        }
    }

    fn notify(self) {
        reactive_graph::effect::batch_local_effects(|| {
            self.collections.notify();
            self.collection_ancestors.notify();
            self.values.notify();
        });
    }
}

/// Allows patching a store field with some new value.
pub trait PatchField {
    /// Patches the field with some new value, only notifying if the value has changed.
    ///
    /// # Arguments
    ///
    /// - **new** - new value
    /// - **path** - path to the field
    /// - **notify** - callback to notify about update
    /// - **keys** - a reference to the KeyMap for the store that's being patched
    fn patch_field(
        &mut self,
        new: Self,
        path: &StorePath,
        notify: &mut PatchNotify<'_>,
        keys: Option<&KeyMap>,
    );
}

/// Allows patching a collection in a store field with a new value, after doing a keyed diff.
///
/// This takes a `key_fn` that is applied to each entry in the collection and returns a
/// unique key. Items in the old collection and new collection with the same key are treated
/// as the same value, and the items are patched using [`PatchField`].
///
/// The exact notification behavior will depend on the collection type. For example, patching
/// a vector or slice-like type should notify on the collection itself if the order of items changes.
/// If all the same keys are present in the same order, however, the parent collection will not
/// be notified; only the keyed items that have changed.
pub trait PatchFieldKeyed<K>
where
    Self: Sized + KeyedAccess<K>,
    for<'a> &'a Self: IntoIterator,
{
    /// Patches a collection with a new value.
    ///
    /// Returns `true` if the structure of the collection changed (items added, removed,
    /// or reordered). Individual item changes are notified via the `notify` callback.
    ///
    /// # Arguments
    ///
    /// - **new** - updated values
    /// - **notify** - callback to notify about the update
    /// - **keys** - a reference to the KeyMap for the store that's being patched
    /// - **key_fn** - callback returning the key from an item in the collection
    /// - **path_at_key** - callback returning a store path for the element in the collection identified by the key
    fn patch_field_keyed(
        &mut self,
        new: Self,
        notify: &mut PatchNotify<'_>,
        keys: Option<&KeyMap>,
        key_fn: impl Fn(<&Self as IntoIterator>::Item) -> K,
        path_at_key: impl Fn(&K) -> Option<StorePath>,
    ) -> bool
    where
        K: Clone + Debug + Send + Sync + PartialEq + Eq + Hash + 'static;
}

macro_rules! patch_primitives {
    ($($ty:ty),*) => {
        $(impl PatchField for $ty {
            fn patch_field(
                &mut self,
                new: Self,
                path: &StorePath,
                notify: &mut PatchNotify<'_>,
                _keys: Option<&KeyMap>
            ) {
                if new != *self {
                    *self = new;
                    notify(path, PatchNotification::Value);
                }
            }
        })*
    };
}

macro_rules! patch_floats {
    ($($ty:ty),*) => {
        $(impl PatchField for $ty {
            fn patch_field(
                &mut self,
                new: Self,
                path: &StorePath,
                notify: &mut PatchNotify<'_>,
                _keys: Option<&KeyMap>
            ) {
                // `!=` is wrong for floats: `NaN != NaN` is `true` (spurious
                // notify on NaN -> NaN) while `+0.0 == -0.0` is `true` (no
                // notify even though the bit pattern changed). `total_cmp`
                // gives a strict total order with the intended semantics.
                if new.total_cmp(self) != core::cmp::Ordering::Equal {
                    *self = new;
                    notify(path, PatchNotification::Value);
                }
            }
        })*
    };
}

patch_floats! { f32, f64 }

patch_primitives! {
    &str,
    String,
    Arc<str>,
    Rc<str>,
    Cow<'_, str>,
    usize,
    u8,
    u16,
    u32,
    u64,
    u128,
    isize,
    i8,
    i16,
    i32,
    i64,
    i128,
    char,
    bool,
    IpAddr,
    SocketAddr,
    SocketAddrV4,
    SocketAddrV6,
    Ipv4Addr,
    Ipv6Addr,
    NonZeroI8,
    NonZeroU8,
    NonZeroI16,
    NonZeroU16,
    NonZeroI32,
    NonZeroU32,
    NonZeroI64,
    NonZeroU64,
    NonZeroI128,
    NonZeroU128,
    NonZeroIsize,
    NonZeroUsize
}

impl<T> PatchField for Option<T>
where
    T: PatchField,
{
    fn patch_field(
        &mut self,
        new: Self,
        path: &StorePath,
        notify: &mut PatchNotify<'_>,
        keys: Option<&KeyMap>,
    ) {
        match (self, new) {
            (None, None) => {}
            (old @ Some(_), None) => {
                old.take();
                notify(path, PatchNotification::Value);
            }
            (old @ None, new @ Some(_)) => {
                *old = new;
                notify(path, PatchNotification::Value);
            }
            (Some(old), Some(new)) => {
                let mut new_path = path.to_owned();
                new_path.push(0);
                old.patch_field(new, &new_path, notify, keys);
            }
        }
    }
}

impl<T> PatchField for Vec<T>
where
    T: PatchField,
{
    fn patch_field(
        &mut self,
        new: Self,
        path: &StorePath,
        notify: &mut PatchNotify<'_>,
        keys: Option<&KeyMap>,
    ) {
        if self.is_empty() && new.is_empty() {
            return;
        }

        if new.is_empty() {
            self.clear();
            notify(path, PatchNotification::Value);
        } else if self.is_empty() {
            self.extend(new);
            notify(path, PatchNotification::Value);
        } else {
            let mut adds = vec![];
            let mut removes_at_end = 0;
            let mut new_path = path.to_owned();
            new_path.push(0);
            for (idx, item) in
                new.into_iter().zip_longest(self.iter_mut()).enumerate()
            {
                match item {
                    EitherOrBoth::Both(new, old) => {
                        old.patch_field(new, &new_path, notify, keys);
                    }
                    EitherOrBoth::Left(new) => {
                        adds.push(new);
                    }
                    EitherOrBoth::Right(_) => {
                        removes_at_end += 1;
                    }
                }
                new_path.replace_last(idx + 1);
            }

            let length_changed = removes_at_end > 0 || !adds.is_empty();
            self.truncate(self.len() - removes_at_end);
            self.append(&mut adds);

            if length_changed {
                notify(path, PatchNotification::Value);
            }
        }
    }
}

impl<K, T> PatchFieldKeyed<K> for Vec<T>
where
    T: PatchField,
{
    fn patch_field_keyed(
        &mut self,
        mut new: Self,
        notify: &mut PatchNotify<'_>,
        keys: Option<&KeyMap>,
        key_fn: impl Fn(<&Self as IntoIterator>::Item) -> K,
        path_at_key: impl Fn(&K) -> Option<StorePath>,
    ) -> bool
    where
        K: Clone + Debug + Send + Sync + PartialEq + Eq + Hash + 'static,
    {
        let mut has_changed = false;

        let mut old_keyed = HashMap::new();
        let mut new_keyed = IndexMap::new();

        // first, calculate keys and indices for all the old values
        for (idx, item) in self.drain(0..).enumerate() {
            let key = key_fn(&item);
            old_keyed.insert(key, (idx, item));
        }

        // then, calculate keys and indices for all the new values
        for (idx, item) in new.drain(0..).enumerate() {
            let key = key_fn(&item);
            new_keyed.insert(key, (idx, item));
        }

        // if there are any old keys not included in the new keys, the list has changed
        for old_key in old_keyed.keys() {
            if !new_keyed.contains_key(old_key) {
                has_changed = true;
            }
        }

        // iterate over the new entries, rebuilding the `new` Vec (which we emptied with `drain` above)
        //
        // because we're using an IndexMap, this will iterate over the values in the same order
        // as the new Vec had them
        //
        // for each entry, either
        // 1) push it directly into the `new` Vec again, or
        // 2) take the old
        for (key, (new_idx, new_value)) in new_keyed {
            let old_at_key = old_keyed.remove(&key);

            match old_at_key {
                None => {
                    // add this item into the new vec
                    new.push(new_value);

                    // not found in old map, list has changed and will trigger
                    has_changed = true;

                    if let Some(path) = path_at_key(&key) {
                        notify(&path, PatchNotification::Value);
                    }
                }
                // found in old map
                Some((old_idx, old_value)) => {
                    // if indices are different, list has changed
                    if old_idx != new_idx {
                        has_changed = true;
                    }

                    // if we had an old value for this key, we're actually going to push the *old*
                    // value into the vec, and then patch it with the new value; because we're iterating
                    // in the new order, it will be at the `new_idx`
                    new.push(old_value);
                    let field_to_patch = &mut new[new_idx];

                    // now we need to actually patch the old item with this key with the new item
                    // we do this by calling patch_field(); to get the correct path, we need to get the
                    // path to the field at this key

                    // we do th
                    if let Some(path) = path_at_key(&key) {
                        field_to_patch
                            .patch_field(new_value, &path, notify, keys);
                    } else {
                        // nothing has read this item through its key, so
                        // nothing listens to its fields: it takes the new
                        // value as it is, and the list notifies
                        *field_to_patch = new_value;
                        has_changed = true;
                    }
                }
            }
        }

        // update the value
        *self = new;

        has_changed
    }
}

impl<K, V> PatchFieldKeyed<K> for HashMap<K, V>
where
    V: PatchField,
    K: Eq + Hash,
{
    fn patch_field_keyed(
        &mut self,
        mut new: Self,
        notify: &mut PatchNotify<'_>,
        keys: Option<&KeyMap>,
        key_fn: impl Fn(<&Self as IntoIterator>::Item) -> K,
        path_at_key: impl Fn(&K) -> Option<StorePath>,
    ) -> bool
    where
        K: Clone + Debug + Send + Sync + PartialEq + Eq + Hash + 'static,
    {
        let mut has_changed = false;

        let mut old_keyed = HashMap::with_capacity(self.len());
        let mut new_keyed = HashMap::with_capacity(new.len());

        // first, calculate keys for all the old values
        for item in self.drain() {
            let key = key_fn((&item.0, &item.1));
            old_keyed.insert(key, item);
        }

        // then, calculate keys and indices for all the new values
        for item in new.drain() {
            let key = key_fn((&item.0, &item.1));
            new_keyed.insert(key, item);
        }

        // if there are any old keys not included in the new keys, the map has changed
        for old_key in old_keyed.keys() {
            if !new_keyed.contains_key(old_key) {
                has_changed = true;
            }
        }

        // iterate over the new entries, rebuilding the `new` map (which we emptied with `drain` above)
        //
        // for each entry, either
        // 1) push it directly into the `new` map again, or
        // 2) take the old value and patch it
        for (key, new_value) in new_keyed {
            let old_at_key = old_keyed.remove(&key);

            match old_at_key {
                None => {
                    // add this item into the new map
                    new.insert(new_value.0, new_value.1);

                    // not found in old map, list has changed and will trigger
                    has_changed = true;

                    if let Some(path) = path_at_key(&key) {
                        notify(&path, PatchNotification::Value);
                    }
                }
                // found in old map
                Some(mut old_value) => {
                    // now we need to actually patch the old item with this key with the new item
                    // we do this by calling patch_field(); to get the correct path, we need to get the
                    // path to the field at this key
                    if let Some(path) = path_at_key(&key) {
                        old_value.1.patch_field(
                            new_value.1,
                            &path,
                            notify,
                            keys,
                        );
                    } else {
                        // as for a Vec: nothing listens to this entry's fields
                        old_value.1 = new_value.1;
                        has_changed = true;
                    }

                    // and we'll insert it into the new map
                    new.insert(new_value.0, old_value.1);
                }
            }
        }

        // update the value
        *self = new;

        has_changed
    }
}

impl<K, V> PatchFieldKeyed<K> for BTreeMap<K, V>
where
    V: PatchField + Clone,
    K: Eq + Ord + Clone,
{
    fn patch_field_keyed(
        &mut self,
        new: Self,
        notify: &mut PatchNotify<'_>,
        keys: Option<&KeyMap>,
        key_fn: impl Fn(<&Self as IntoIterator>::Item) -> K,
        path_at_key: impl Fn(&K) -> Option<StorePath>,
    ) -> bool
    where
        K: Clone + Debug + Send + Sync + PartialEq + Eq + Hash + 'static,
    {
        let mut has_changed = false;
        let mut old_keyed = BTreeMap::new();
        let mut new_keyed = BTreeMap::new();

        // first, calculate keys for all the old values
        //
        // BTreeMap doesn't have a drain method - https://github.com/rust-lang/rust/issues/81074
        for item in self.iter() {
            let key = key_fn(item);
            old_keyed.insert(key, (item.0.clone(), item.1.clone()));
        }

        // then, calculate keys and indices for all the new values
        //
        // BTreeMap doesn't have a drain method - https://github.com/rust-lang/rust/issues/81074
        for item in new {
            let key = key_fn((&item.0, &item.1));
            new_keyed.insert(key, item);
        }

        let mut new = BTreeMap::new();

        // if there are any old keys not included in the new keys, the map has changed
        for old_key in old_keyed.keys() {
            if !new_keyed.contains_key(old_key) {
                has_changed = true;
            }
        }

        // iterate over the new entries, rebuilding the `new` map (which we emptied with `drain` above)
        //
        // for each entry, either
        // 1) push it directly into the `new` map again, or
        // 2) take the old value and patch it
        for (key, new_value) in new_keyed {
            let old_at_key = old_keyed.remove(&key);

            match old_at_key {
                None => {
                    // add this item into the new map
                    new.insert(new_value.0, new_value.1);

                    // not found in old map, list has changed and will trigger
                    has_changed = true;

                    if let Some(path) = path_at_key(&key) {
                        notify(&path, PatchNotification::Value);
                    }
                }
                // found in old map
                Some(mut old_value) => {
                    // now we need to actually patch the old item with this key with the new item
                    // we do this by calling patch_field(); to get the correct path, we need to get the
                    // path to the field at this key
                    if let Some(path) = path_at_key(&key) {
                        old_value.1.patch_field(
                            new_value.1,
                            &path,
                            notify,
                            keys,
                        );
                    } else {
                        // as for a Vec: nothing listens to this entry's fields
                        old_value.1 = new_value.1;
                        has_changed = true;
                    }

                    // and we'll insert it into the new map
                    new.insert(new_value.0, old_value.1);
                }
            }
        }

        // update the value
        *self = new;

        has_changed
    }
}

macro_rules! patch_tuple {
	($($ty:ident),*) => {
		impl<$($ty),*> PatchField for ($($ty,)*)
		where
			$($ty: PatchField),*,
		{
            fn patch_field(
                &mut self,
                new: Self,
                path: &StorePath,
                notify: &mut PatchNotify<'_>,
                keys: Option<&KeyMap>
            ) {
                let mut idx = 0;
                let mut new_path = path.to_owned();
                new_path.push(0);

                paste::paste! {
                    #[allow(non_snake_case)]
                    let ($($ty,)*) = self;
                    let ($([<new_ $ty:lower>],)*) = new;
                    $(
                        $ty.patch_field([<new_ $ty:lower>], &new_path, notify, keys);
                        idx += 1;
                        new_path.replace_last(idx);
                    )*
                }
            }
        }
    }
}

impl PatchField for () {
    fn patch_field(
        &mut self,
        _new: Self,
        _path: &StorePath,
        _notify: &mut PatchNotify<'_>,
        _keys: Option<&KeyMap>,
    ) {
    }
}

patch_tuple!(A);
patch_tuple!(A, B);
patch_tuple!(A, B, C);
patch_tuple!(A, B, C, D);
patch_tuple!(A, B, C, D, E);
patch_tuple!(A, B, C, D, E, F);
patch_tuple!(A, B, C, D, E, F, G);
patch_tuple!(A, B, C, D, E, F, G, H);
patch_tuple!(A, B, C, D, E, F, G, H, I);
patch_tuple!(A, B, C, D, E, F, G, H, I, J);
patch_tuple!(A, B, C, D, E, F, G, H, I, J, K);
patch_tuple!(A, B, C, D, E, F, G, H, I, J, K, L);
patch_tuple!(A, B, C, D, E, F, G, H, I, J, K, L, M);
patch_tuple!(A, B, C, D, E, F, G, H, I, J, K, L, M, N);
patch_tuple!(A, B, C, D, E, F, G, H, I, J, K, L, M, N, O);
patch_tuple!(A, B, C, D, E, F, G, H, I, J, K, L, M, N, O, P);
patch_tuple!(A, B, C, D, E, F, G, H, I, J, K, L, M, N, O, P, Q);
patch_tuple!(A, B, C, D, E, F, G, H, I, J, K, L, M, N, O, P, Q, R);
patch_tuple!(A, B, C, D, E, F, G, H, I, J, K, L, M, N, O, P, Q, R, S);
patch_tuple!(A, B, C, D, E, F, G, H, I, J, K, L, M, N, O, P, Q, R, S, T);
patch_tuple!(
    A, B, C, D, E, F, G, H, I, J, K, L, M, N, O, P, Q, R, S, T, U
);
patch_tuple!(
    A, B, C, D, E, F, G, H, I, J, K, L, M, N, O, P, Q, R, S, T, U, V
);
patch_tuple!(
    A, B, C, D, E, F, G, H, I, J, K, L, M, N, O, P, Q, R, S, T, U, V, W
);
patch_tuple!(
    A, B, C, D, E, F, G, H, I, J, K, L, M, N, O, P, Q, R, S, T, U, V, W, X
);
patch_tuple!(
    A, B, C, D, E, F, G, H, I, J, K, L, M, N, O, P, Q, R, S, T, U, V, W, X, Y
);
patch_tuple!(
    A, B, C, D, E, F, G, H, I, J, K, L, M, N, O, P, Q, R, S, T, U, V, W, X, Y,
    Z
);

#[cfg(test)]
mod tests {
    use super::PatchField;
    use crate::path::StorePath;

    fn notify_count<T: PatchField>(mut value: T, new: T) -> usize {
        let path = StorePath::default();
        let mut count = 0usize;
        value.patch_field(new, &path, &mut |_, _| count += 1, None);
        count
    }

    #[test]
    fn patching_float_uses_total_cmp_semantics() {
        // NaN -> NaN is the same value, so it must not notify
        assert_eq!(notify_count(f32::NAN, f32::NAN), 0);
        assert_eq!(notify_count(f64::NAN, f64::NAN), 0);

        // +0.0 -> -0.0 is observably different, so it must notify
        assert_eq!(notify_count(0.0f32, -0.0f32), 1);
        assert_eq!(notify_count(0.0f64, -0.0f64), 1);

        // ordinary distinct/equal values behave as expected
        assert_eq!(notify_count(1.0f32, 2.0f32), 1);
        assert_eq!(notify_count(1.0f64, 1.0f64), 0);
    }
}
