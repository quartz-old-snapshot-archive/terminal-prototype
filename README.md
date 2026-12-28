# terminal

Terminal service and graphical console for [quartz](https://github.com/quartz-system/quartz). See the [user guide](terminal.md).

This repository tracks the application source separately. It uses the quartz Rust workspace and native build tools. Keep this checkout in a directory named `terminal` beside `quartz`.

From a clean quartz checkout, import your changes and build the gems.

```
cargo quartz sync-app terminal
cargo quartz image compositions/opal.plan
```

Review the changes under `applications/terminal` before committing them to quartz. The OS includes its own copy so a normal build works offline without this checkout.
