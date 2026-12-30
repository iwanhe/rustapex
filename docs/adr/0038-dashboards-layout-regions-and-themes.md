# ADR-0038: Dashboards read rows like reports, layout regions hold regions, and themes are tokens

- Status: Accepted
- Date: 2026-12-30

## Context

Session 26 of Phase 4 covers E06-011 (#52: chart and KPI regions from a query, with aggregation in
the query builder; acceptance: a dashboard renders charts from data), E06-014 (#53: tabs, cards and
modal regions; acceptance: the registry covers the new types) and E12-002 (#70: theme definitions
in metadata, validated, with no arbitrary CSS; acceptance: switching the theme changes the runtime's
look and contrast checks pass).

Reports already read their rows through one endpoint
(`GET /api/v1/runtime/apps/{slug}/regions/{region}/rows`) that applies the viewer's authorization,
row policies (ADR-0029) and page-state binds (ADR-0022). The renderer allowlists components
(ADR-0005) and never renders metadata as HTML. `application.settings.theme` existed since 1.0 but
named nothing: the runtime ignored it.

## Decision

### Schema 1.6

1. **Five region types.** `chart` (`chart.type` bar, line or pie, `label_column`, 1 to 5
   `value_columns`, a pie takes one, `max_points` 1 to 500, default 50), `kpi` (`value_column`,
   optional `caption_column` and a number `format_mask`), `cards` (`title_column`, optional
   `body_column`, `badge_column` and up to 4 `meta_columns`), `tabs` (each child region is a tab,
   labelled by its `title`) and `modal` (child regions in a dialog, opened by a button labelled
   `modal.open_label`, named by the region's `title`). Each options object belongs to its type only.
2. **Aggregate query builders.** A query builder may take `group_by` and up to 10 `aggregates`
   (`count`, `sum`, `avg`, `min`, `max`, each `as` an output column; `count` without a column counts
   rows). Every selected column must be grouped; `select` may be empty when aggregates are read.
   The function comes from a closed list and every identifier is quoted (ADR-0008): no SQL text from
   metadata. Output columns are `select` then the aliases, so validation checks every column a
   chart, KPI or cards region names against them (or against a table source's listed columns).
3. **Themes are tokens.** `themes` (at most 20) hold an `id`, a `name`, eight colours as `#rrggbb`
   (`primary`, `on_primary`, `background`, `surface`, `text`, `muted`, `border`, `danger`), a
   `font` (`system`, `serif`, `monospace`) and a `radius` (`none`, `small`, `medium`, `large`).
   There is no CSS field, and the JSON Schema closes every object. `settings.theme` must be
   `default` or a theme's id.
4. **Contrast is a validation rule.** Every text pair the runtime draws must meet WCAG 2.2 AA
   (4.5:1): text and muted on background and on surface, `on_primary` on primary and on danger,
   and danger on surface. A theme that fails is invalid metadata, so it cannot be published.
   Borders are decoration and are not checked.
5. **Migration.** 1.5 → 1.6 changes nothing but `schema_version`, except that a
   `settings.theme` other than `default` is reset to `default`: it named nothing before 1.6, so the
   look does not change.

### Runtime

6. **One rows endpoint.** Charts, KPIs and cards read their rows from the report endpoint, so
   authorization (also of enclosing tabs and modals), row policies and binds hold unchanged. A chart
   always reads the first `max_points` rows and a KPI the first row, in the source's own order:
   the server ignores the request's page, size, sort, filters and search for them. Cards page like
   a report.
7. **Charts are SVG from numbers.** The web app computes geometry in `lib/charts.ts` and draws
   `rect`, `polyline`, `circle` and `path` elements whose attributes are numbers; labels and
   values are text nodes. Each chart has an accessible name, a legend and a visually hidden data
   table. Values that are not numbers count as 0. No chart library is added.
8. **Tabs and modals are client components** that receive the child regions already rendered by
   the page renderer and follow the WAI-ARIA tabs and dialog patterns: arrow keys, Home and End
   move between tabs; the dialog takes focus, keeps it inside, closes with Escape or Close and gives
   focus back to its button. The Page Designer shows a modal's regions in place.
9. **Themes become custom properties.** The runtime chrome sets the chosen theme's tokens as CSS
   custom properties on its outermost element: `--app-primary`, `--app-on-primary` and
   `--app-danger` feed the new `primary`, `on-primary` and `danger` utilities, and the Tailwind
   palette steps the runtime draws with (`white`, `slate-50` to `slate-900`, `rose-600/700`) take
   the surface, background, border, muted and text colours. `themeStyle` writes only known
   properties, and only values that match `#rrggbb` or come from the closed font and radius lists,
   so a theme can never carry CSS into the page. The builder keeps its own look.

## Consequences

- Dashboards need no new endpoint, permission or migration, and every security rule of reports
  applies to them.
- The Purchase Request demo (1.11.0) gains a Dashboard page (two KPIs, a bar and a pie chart, cards
  in tabs and a dialog) and the `harbor` theme. Its row policies limit the figures per department.
- The Builder adds the new region types from the palette (charts, KPIs and cards with a table and
  placeholder columns, tabs and modals with a first child region); their options are shown in the
  inspector and kept as they are until they get editors, as for grids (ADR-0037).
- Components outside the runtime renderer, like the builder, are not themed.
