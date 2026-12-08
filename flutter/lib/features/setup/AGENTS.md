# Setup guide

`features/setup/` is the web's `/welcome`: a guide that walks a new administrator through the server, one step a page.

- **The steps and their order are `SetupStep` (`setup_progress.dart`)**, a port of `STEPS` in `web/src/lib/setup.svelte.ts`; each is a widget in `steps/`. A step's key is the web's `?step=` and what progress records: change both clients together, and never rename one.
- **Progress is the `admin.setupGuide` preference in the web's shape** (`{seen: [...], finished}`), read at bootstrap into `SessionService.setupProgress`, so a guide begun in a browser resumes here. `markSeen` and `finishSetup` save the whole record; keys this app doesn't know stay in it.
- A step drives the footer only through `StepContext.setNav`, a `StepNav.claim()` taken as the step was entered: a step animating out keeps running, and what it sets then is dropped. A write while building (a step's `initState`) lands after the frame. An `action` completing with `true` keeps the guide on the step.
- A step's controls are Administration's own widgets (`InferenceController`, `AcceleratorPackTile`, `StorageFolders`, `EmbeddingSettings`, `MarkerSettings`, `PhotoModels`, `PhotoVideoPolicy`, `PhotoKeyBackup`, `BackgroundPriority`, the plugin sheets) or the same mutations, so a setting has one home.
- It opens through `openSetupGuide`, or in place of the shell on first run (`SessionService.welcome`). Home's empty state, Administration's resume card and its Setup guide row offer it until it's finished.
- While it's up, `LibrarySetup` follows every library's scan and toasts only failures.
