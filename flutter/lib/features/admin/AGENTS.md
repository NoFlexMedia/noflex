# Administration

`features/admin/` is the web's Administration page: a section list beside the open section, or leading to it on a phone. Only `viewer.isAdmin` sees the entry.

- The open section is a signal rather than a route, so unfolding keeps the place.
- Each section asks for what it needs and stops when it's closed. Only the libraries, users and plugins (`AdminController.admin`) and the live host sample (`LiveStatus`) are shared.
- **Admin queries and subscriptions use `FetchPolicy.NoCache`**, or the normalized cache would keep every log line and stream forever.
- Pushed status follows with `LiveQuery`, logs and plugin events with `Tail` (see [GraphQL](../../../AGENTS.md#graphql)).
