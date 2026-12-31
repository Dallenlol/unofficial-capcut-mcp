# What we know about CapCut's project files

Learned from CapCut desktop 10.2.0 beta 3 on macOS, December 30, 2026, by changing things in CapCut and reading what it saved, then writing projects ourselves and opening them. Check these again after a CapCut update.

## Projects

- Projects are plain JSON in `~/Movies/CapCut/User Data/Projects/com.lveditor.draft/<name>/`. Minimal records are accepted, and so are blank device ids.
- Times are whole microseconds. A clip's timeline length is its source length divided by its speed.
- CapCut holds the project's `.locked` file while it is open. Never write then: CapCut would overwrite it.
- New projects must be added to the Home list while CapCut is closed.

## Keyframes

- `time_offset` is in **source** time: `source start + seconds into the clip * speed`. Confirmed on a 2x clip.
- Tint is `KFTypeHue`. Log wheels strength is `KFTypeLogColorWheelIntensity`.
- The other slider names are `KFType` plus Temperature, Saturation, Brightness, Contrast, Sharpen, HightLight, Shadow, White, Black, Clear, Fade, LightSensatione, Vignetting, Particle (the spelling is CapCut's).
- Easing: `curveType` is `FreeCurveInOut`. The earlier keyframe gets `right_control.x = 0.42 * gap`, the later one `left_control.x = -0.42 * gap`, both with y 0. Filmed and measured for ease, ease in and ease out.
- Mask keyframes are `KFTypeCommonMask` plus PositionX, PositionY, SizeWidth, SizeHeight, Rotation, Feather, RoundCorner, Expansion.
- Width and height animate separately (`KFTypeScaleX`, `KFTypeScaleY`) once the clip's `uniform_scale.on` is false.
- `config.maintrack_adsorb` is the main track magnet. When it is false, gaps on the main track are there on purpose.

## Speed curves

- `materials.speeds` with `mode: 1` and `curve_speed.speed_points [{x, y}]`; x is the share of the source, y the speed.
- Between two points CapCut eases the speed (smoothstep) **over time, not over the clip**, so a piece takes `2 * dx / (speed 1 + speed 2)` of the source length. We measured this by filming CapCut playing a clip with numbered frames. With any other clip length the footage runs out early or gets cut off.

## Colour

- Basic sliders are stored as the number on screen / 50. Sharpen, clarity, particles and fade are / 100.
- CapCut also stores natural saturation, dehaze, backlight, restore detail, levels and soften. The Mac app shows no slider for them, so we leave them out: you couldn't see or adjust them.
- Log wheels: `materials.log_color_wheels` with `shadow`, `midtone`, `highlight`, `offset`.
- LUT: a `materials.effects` record of type `lut`; its path is the .cube file, a semicolon, then CapCut's own `DefaultAdjustBundle/FC` folder. It renders with only that. The name shows in the menu only if the file is also in `Resources/Lut/LutImportCfg.json`, which we add to while CapCut is closed.
- Clicking a clip with Adjust open makes CapCut add an empty red HSL entry. It is not a user change.

## Text

- Style ranges count UTF-16 units, so an emoji counts as two.
- "Character" spacing is stored / 20. "Line" spacing is 0.02 + number / 20.
- Word-by-word caption styles are animations of type `caption`. They do nothing unless the text record has `words {start_time, end_time, text}`: milliseconds from the start of the caption, with each space listed as its own entry. Confirmed by giving words uneven times and looking.
- Text wraps only with `force_apply_line_max_width: true`; `line_max_width` alone does nothing, and long lines run off the frame.
- A text effect is an `effectStyle {id, path}` in each style range plus a `materials.effects` record of type `text_effect`. CapCut saves that record twice with the same id, so identical duplicates are normal.
- Records can point at other records and not only at clips: a text template lists its texts in `text_info_resources`. Look for ids everywhere before deleting a record as unused.

## Effects, filters, stickers and animations

- The catalogue is the most recently changed `Cache/ressdk_db/<n>/rp.db`, table `http_cache`. `common_attr.effect_type`: 1 text effect, 2 sticker, 7 and 8 video effect, 10 font, 12 filter, 13 clip animation, 18 text animation, 19 transition. `business_info.json_str.is_vip` means Pro.
- Files are in `Cache/effect/<id>/<md5>`, stickers in `Cache/artistEffect/<id>/<md5>`.
- Leave `path` empty for something not downloaded and CapCut fetches it by id when the project opens. This works for transitions, filters, effects, stickers and animations, but **not** for text effects.
- Draw order (`render_index`): filters from 10000, effects from 11000, text and stickers from 14000 on one shared counter, adjustment layers 0.
- Animations are `material_animations` of type `sticker_animation`. An out animation starts at clip length minus its own length. A loop starts at 0.
- Canvas blur has four levels: 0.0625, 0.375, 0.75, 1.0. Blend modes are listed in the app's `Resources/MixMode/MixMode.json`.
- Stabilize is `stable.stable_level` 1 to 3. CapCut does the work itself when the project opens.

## Export

- The export dialog is its own window. CapCut renders to a hidden `.__capcut_export_temp_folder_<time>__` folder as soon as the dialog opens. A file in there does **not** mean Export was pressed.
- A free export at 1080p had no watermark, although the dialog offers "Remove watermark" as a Pro switch.

## Operating the app without the user's mouse

- `CGEventPostToPid` alone does nothing in CapCut. A mouse event also needs the window number in fields 51, 91 and 92, subtype 3, and its place inside the window through `CGEventSetWindowLocation`. The last one and field 51 aren't documented by Apple.
- To people without Pro, the title bar offers it for a price. That is the only button there without an accessibility name, about 120 points wide, left of Export. Nothing readable about the plan was found in CapCut's own files.
- In the background CapCut ignores its title bar, the keyboard and drags out of the media bin. Setting a text box through Accessibility changes the box but **not** the caption.
- Some clicks, such as a second one on a clip in the media bin, make CapCut bring itself to the front about a second later. Right-click menus open at the user's real mouse, wherever the click was sent.
- Menu items work in the background but bring CapCut to the front, and Split did nothing. The toolbar buttons work every time.
- `screencapture -l` adds attached windows unless `-a` is given.
