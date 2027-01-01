#[cfg(not(feature = "ssr"))]
pub mod tests {
    use leptos::{
        server,
        server_fn::{Http, ServerFn, ServerFnError, codec, xxhash_rust},
    };
    use std::any::TypeId;

    #[test]
    fn server_default() {
        #[server]
        pub async fn my_server_action() -> Result<(), ServerFnError> {
            Ok(())
        }
        assert_eq!(
            <MyServerAction as ServerFn>::PATH
                .trim_end_matches(char::is_numeric),
            "/api/my_server_action"
        );
        assert_eq!(
            TypeId::of::<<MyServerAction as ServerFn>::Protocol>(),
            TypeId::of::<Http<codec::PostUrl, codec::Json>>()
        );
    }

    #[test]
    fn server_default_url() {
        #[server]
        pub async fn my_server_action() -> Result<(), ServerFnError> {
            Ok(())
        }
        let location = concat!(
            env!("CARGO_PKG_NAME"),
            "@",
            env!("CARGO_PKG_VERSION"),
            ":",
            module_path!()
        );
        assert_eq!(
            <MyServerAction as ServerFn>::PATH,
            format!(
                "/api/my_server_action{}",
                xxhash_rust::const_xxh64::xxh64(location.as_bytes(), 0)
            )
        );
    }

    #[test]
    fn server_full_legacy() {
        #[server(FooBar, "/foo/bar", "Cbor", "my_path")]
        pub async fn my_server_action() -> Result<(), ServerFnError> {
            Ok(())
        }
        assert_eq!(<FooBar as ServerFn>::PATH, "/foo/bar/my_path");
        assert_eq!(
            TypeId::of::<<FooBar as ServerFn>::Protocol>(),
            TypeId::of::<Http<codec::Cbor, codec::Cbor>>()
        );
    }

    #[test]
    fn server_all_keywords() {
        #[server(endpoint = "my_path", encoding = "Cbor", prefix = "/foo/bar", name = FooBar)]
        pub async fn my_server_action() -> Result<(), ServerFnError> {
            Ok(())
        }
        assert_eq!(<FooBar as ServerFn>::PATH, "/foo/bar/my_path");
        assert_eq!(
            TypeId::of::<<FooBar as ServerFn>::Protocol>(),
            TypeId::of::<Http<codec::Cbor, codec::Cbor>>()
        );
    }

    #[test]
    fn server_mix() {
        #[server(FooBar, endpoint = "my_path")]
        pub async fn my_server_action() -> Result<(), ServerFnError> {
            Ok(())
        }
        assert_eq!(<FooBar as ServerFn>::PATH, "/api/my_path");
        assert_eq!(
            TypeId::of::<<FooBar as ServerFn>::Protocol>(),
            TypeId::of::<Http<codec::PostUrl, codec::Json>>()
        );
    }

    #[test]
    fn server_name() {
        #[server(name = FooBar)]
        pub async fn my_server_action() -> Result<(), ServerFnError> {
            Ok(())
        }
        assert_eq!(
            <FooBar as ServerFn>::PATH.trim_end_matches(char::is_numeric),
            "/api/my_server_action"
        );
        assert_eq!(
            TypeId::of::<<FooBar as ServerFn>::Protocol>(),
            TypeId::of::<Http<codec::PostUrl, codec::Json>>()
        );
    }

    #[test]
    fn server_prefix() {
        #[server(prefix = "/foo/bar")]
        pub async fn my_server_action() -> Result<(), ServerFnError> {
            Ok(())
        }
        assert_eq!(
            <MyServerAction as ServerFn>::PATH
                .trim_end_matches(char::is_numeric),
            "/foo/bar/my_server_action"
        );
        assert_eq!(
            TypeId::of::<<MyServerAction as ServerFn>::Protocol>(),
            TypeId::of::<Http<codec::PostUrl, codec::Json>>()
        );
    }

    #[test]
    fn server_encoding() {
        #[server(encoding = "GetJson")]
        pub async fn my_server_action() -> Result<(), ServerFnError> {
            Ok(())
        }
        assert_eq!(
            <MyServerAction as ServerFn>::PATH
                .trim_end_matches(char::is_numeric),
            "/api/my_server_action"
        );
        assert_eq!(
            TypeId::of::<<MyServerAction as ServerFn>::Protocol>(),
            TypeId::of::<Http<codec::GetUrl, codec::Json>>()
        );
    }

    #[test]
    fn server_endpoint() {
        #[server(endpoint = "/path/to/my/endpoint")]
        pub async fn my_server_action() -> Result<(), ServerFnError> {
            Ok(())
        }
        assert_eq!(
            <MyServerAction as ServerFn>::PATH,
            "/api/path/to/my/endpoint"
        );
        assert_eq!(
            TypeId::of::<<MyServerAction as ServerFn>::Protocol>(),
            TypeId::of::<Http<codec::PostUrl, codec::Json>>()
        );
    }

    #[test]
    fn server_const_endpoint() {
        mod routes {
            pub const NESTED_ENDPOINT: &str = "///nested/endpoint";
        }

        const PLAIN_ENDPOINT: &str = "plain_endpoint";
        const SLASH_ENDPOINT: &str = "/slash/endpoint";
        const EMPTY_ENDPOINT: &str = "";

        #[server(endpoint = PLAIN_ENDPOINT)]
        pub async fn plain_action() -> Result<(), ServerFnError> {
            Ok(())
        }
        assert_eq!(<PlainAction as ServerFn>::PATH, "/api/plain_endpoint");

        #[server(endpoint = SLASH_ENDPOINT)]
        pub async fn slash_action() -> Result<(), ServerFnError> {
            Ok(())
        }
        assert_eq!(<SlashAction as ServerFn>::PATH, "/api/slash/endpoint");

        #[server(endpoint = routes::NESTED_ENDPOINT)]
        pub async fn nested_action() -> Result<(), ServerFnError> {
            Ok(())
        }
        assert_eq!(<NestedAction as ServerFn>::PATH, "/api/nested/endpoint");

        #[server(endpoint = EMPTY_ENDPOINT)]
        pub async fn empty_action() -> Result<(), ServerFnError> {
            Ok(())
        }
        assert_eq!(<EmptyAction as ServerFn>::PATH, "/api/");

        #[server(endpoint = concat!("via_", "concat"))]
        pub async fn concat_action() -> Result<(), ServerFnError> {
            Ok(())
        }
        assert_eq!(<ConcatAction as ServerFn>::PATH, "/api/via_concat");
    }
}
