# Plume themes

Save a UTF-8 CSS file such as `Ink.css` directly in this folder. In **Settings → Appearance → Theme**, choose **Ink**. Plume refreshes the theme list and previews edits to the selected file while Appearance is open.

Use `:scope` for colors shared by the workspace, navigation and status bar. The system’s light or dark palette supplies any colors you leave unspecified.

```css
:scope {
  --paper: #202128;
  --canvas: #24252d;
  --panel: #292b34;
  --ink: #e8ebf3;
  --muted: #afb6c8;
  --line: #3c4151;
}
```

Each theme is a single CSS file up to 128 KiB. Share the file to let another writer install it in their own themes folder.
