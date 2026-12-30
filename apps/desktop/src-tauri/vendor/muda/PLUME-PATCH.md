# Plume’s Muda patch

This is the source of the published Muda 0.19.3 crate, with its original license files. Plume patches the crate locally to add a per-window Slate palette to the existing Windows dark menu renderer. The patch changes the native menu bar and its hovered items. It also lets the menus that open be dark or light like the theme of Plume, whatever Windows uses. Windows continues to handle menu commands, keyboard navigation, popup menus, and the high-contrast fallback.
