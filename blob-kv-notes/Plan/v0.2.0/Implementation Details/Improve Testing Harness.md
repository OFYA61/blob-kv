### Solve race condition on acquiring web socket for the server

- [x] allow the server to accept `0` as port to pick any available port and communicate this in it's config folder in a file
- [x] stop using the CLI for e2e tests, rely on the `blob-kv-client` crate
- [x] show server logs on the test harness