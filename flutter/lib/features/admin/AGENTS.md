# Administration

`features/admin/` is the web's Administration page. Only `viewer.isAdmin` sees the entry.

- **Sections are `AdminSection` in `admin_controller.dart`, grouped by `AdminGroup` as the web's `GROUPS` (`AdminNav.svelte`)**, each with its `about` line. Keep their order, labels and groups the same as the web's; `AdminNav` lists them beside the open section when there's room, and in a sheet from the picker on a phone.
- The open section is a signal rather than a route, so unfolding keeps the place.
- Each section asks for what it needs and stops when it's closed. Only the libraries, users and plugins (`AdminController.admin`) and the live host sample (`LiveStatus`) are shared.
- **Admin queries and subscriptions use `FetchPolicy.NoCache`**, or the normalized cache would keep every log line and stream forever.
- Pushed status follows with `LiveQuery`, logs and plugin events with `Tail` (see [GraphQL](../../../AGENTS.md#graphql)).
- Photos (`admin_photos.dart`) shows bytes per user, never what's in a library, and backs up the server's key files: into Downloads on a computer, through the system's save dialog on a phone.
