# Plume’s Muda patch

This is the source of the published Muda 0.19.3 crate, with its original license files. Plume patches the crate locally to add a per-window Slate palette to the existing Windows dark menu renderer. The patch changes the native menu bar and its hovered items. Windows continues to handle menu commands, keyboard navigation, popup menus, and the high-contrast fallback.
