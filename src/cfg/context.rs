use fractic_context::define_ctx_view;

define_ctx_view!(
    name: AppStoreCtxView,
    env {},
    secrets {
        APPLE_API_KEY: String,
        APPLE_KEY_ID: String,
        APPLE_ISSUER_ID: String,
    },
    deps_overlay {},
    req_impl {}
);

define_ctx_view!(
    name: GooglePlayCtxView,
    env {
        GOOGLE_WORKLOAD_IDENTITY_AUDIENCE: String,
        GOOGLE_SERVICE_ACCOUNT: String,
    },
    secrets {},
    deps_overlay {},
    req_impl {}
);
