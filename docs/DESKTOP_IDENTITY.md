# Desktop identity integration

Source [Omera UI 1.0 at 62ee626](https://github.com/BerryUIKI/Omera-Brand-Identity/tree/62ee626/ui). The runtime keeps the existing theme string. Classic uses midnight, light or system. Jade adds the jade- prefix. Explicit system choices track the OS. New configurations default to midnight. Graphite remains available for compatibility.

The toolbar uses W6 at 68 CSS px. Desktop installers use the approved ICO and ICNS. Shared text roles use Geist and Geist Mono. Sidebar and inspector start at 222 and 326 px unless the user saved widths. Under 1150 px the library rail leaves the center available for browsing. B and I open one side at a time. Returning to a wide viewport restores the prior open states.

## Coverage

- 01–04 and 07–10 use the live virtual gallery, sidebar, table and inspector with shared tokens. Existing overlay placement, metadata rows, menus and user zoom remain.
- 05–06 retain native detail and comparison behavior. Screens 11–15 and 17–24 use existing dialogs and task flows with shared font and palette changes. Their layouts still need individual alignment with the design proofs.
- 16 uses the existing platform controls. Verify installed Windows and macOS builds separately.

Browser checks use disposable IPC fixtures with generated art. Check fresh and saved preferences in all four themes, reduced motion, stack expansion, rapid scrolling, rail layout at 960 × 640 and I to open details. Verify file protection, live queues, installation and platform-specific drag regions in a separate native acceptance pass before release.
