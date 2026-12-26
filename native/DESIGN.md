# Neo Dell Control

The desktop window follows the selected M1 light and M3 dark designs. It answers three questions at a glance. How hot is the machine? Who controls cooling? How fast is each fan turning?

## Windows and Linux

- Open at 1024 × 680 logical pixels. At 800 × 560 keep the compact navigation rail, shorten the plot and let long pages scroll. The menu button expands labels. Keep the system caption buttons, drag region and keyboard focus behavior.
- On supported Windows desktops request the system Acrylic backdrop when the window opens. A single translucent tint and quiet raised surfaces keep readings legible over other windows. Leave the system in charge of transparency preferences and inactive windows. On Linux use an opaque base with the same hierarchy. The product targets Windows and Linux desktops.
- Use the installed UI font, including system CJK fallback. Body 14, small captions 12, section headings 18–22, machine name 26, current temperatures 28. Use regular weight for units. Keep numbers aligned when samples change. Use a 4 point grid, 8 point corners for panes and menus, 4 for controls, fine neutral keylines. Native dialogs handle confirmation.
- Keep one set of outline SVG icons. Icon-only buttons include a tooltip, a name, a visible focus outline and a keyboard action. Return and Space activate, Escape dismisses. Keep the hardware actions available through the navigation rail. The title bar, per-page headings and actions have different jobs.
- The overview has one temperature plot and a smaller device pane. CPU is blue and GPU is violet in both appearances. The laptop is an illustration. The profile control below it changes the persistent firmware mode. Temporary fan ownership has a separate status and action below the chart. M1 shows a thin speed ring. M3 shows a fan icon and horizontal speed track. Both use current RPM divided by that fan's own nominal maximum. With no calibrated maximum show the reading without a fraction. Paginate beyond three fans and keep physical identifiers.
- Missing values use an em dash. No demo values in live mode. Plot against time and label the units. Put unavailable actions next to the reason. Keep the recovery action available after a failed handoff. Confirm hardware writes at the point where their consequences are known.

## Motion inventory

Use the same short timings across all pages. Respect reduced motion. The software has no idle decorative animations or sound.

| Surface | Change | Treatment |
| --- | --- | --- |
| Window and rail | Hover, press, focus, selection | Short native background transition, immediate focus outline and selected stripe. Keep the caption controls native. |
| All pages | Navigation, navigation width and appearance | Preserve the data store, change the active surface once. Keep transitions out of the way of keyboard navigation. Switch colors with the platform appearance. |
| Overview | New sample, time range, fan bank | Update chart data and speed indicators in place. No chart entrance replay. Inspection follows the pointer or keyboard immediately. |
| Fans | Change target, mode, curve point or timer | Native slider thumb or plot handle follows input. Tabs move their indicator. Do not animate a measured value toward a requested value. |
| Battery | Thresholds and capacity history | Direct manipulation for bounds and cursor. Refresh the displayed period in place. |
| Profiles | Select, save, remove or assign | Stable profile identity. Selection changes as a unit. A changed assignment disables automatic switching immediately. |
| Device and preferences | Probe, pending operation, result | Show text status in place and keep controls stable. The operating system animates confirmation and tray menus. |
| Menus and switches | Open, close or change value | Use native NSH popup motion and switch state. Disable unavailable choices and keep focus visible. |
| Faults and handoff | Stop, timeout, loss of control | Present the current firmware state immediately. Never delay an action or obscure a failure for motion. |
