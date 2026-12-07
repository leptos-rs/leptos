For general information about Leptos, see `README.md`. Additional useful information is found in `CONTRIBUTING.md` and `ARCHITECTURE.md`.

### AI Contributions

This project does not ban the use of AI in contributions. However, it does have an AI policy (`AI_POLICY.md`) with some guidelines for what kinds of contributions are useful.

In particular, we want to emphasize that a good issue is worth more to the project than a PR.

A good issue:
1) Follows the GitHub issue template we provide
2) Contains a minimal, reproducible example (MRE)/small, self-contained example (SSCE) that resembles *ordinary application code* (not a synthetic example built from internal APIs that ordinary users wouldn't use.) It's okay if the MRE is not deterministic; provide an example call with a command-line tool that shows how many concurrent requests exhibit the broken behavior at some rate.

This is a community project maintained by volunteers with a relatively limited amount of time to devote to code review. If the user understands the domain well, is a regular contributor, or wants to learn more about how the framework works and continue contributing over time, PRs are welcome (including with AI assistance). If they mostly just want to report a bug, or are making drive-by PRs to a large number of projects, then we'd prefer they open a good issue and let the maintainers identify the right fix. 

In any case, please follow the stylistic conventions of surrounding code when making contributions. (For example, if none of a struct's fields have comments on them and you're adding a new field, you probably don't need to add a comment; internal functions don't need multiline doc comments; etc.)

### A Note on Tests

This repo contains a built-in e2e test setup in `examples/regression`, which is used to add integration tests for many PRs and issues. If you’re making a change to the router in particular, adding a test here is almost always better than (for example) creating your own custom test harness in the `router` directory.
