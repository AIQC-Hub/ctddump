# `dedup`

Remove the obvious duplicate profiles from a produced **Parquet** data file:
the duplicates by date and position (as in ctddump 0.42) and copies with the
same values.
Profiles linked in other ways stay.

```
ctddump dedup [OPTIONS] <src.parquet> <dest.parquet>
```

When the input has [`markdup`](./markdup.md)'s `dup_drop` column, `dedup`
drops the profiles marked `true` and keeps the rest. A file marked by 0.43.0
(with `dup_keep` but no `dup_drop`) keeps only its `dup_keep` profiles, as
0.43.0 did. Otherwise `dedup` finds the groups itself, with the same rules and
options as `markdup`, and drops the same profiles. Profiles in no group are
always kept.

`is_dup` is set again: `true` where the profile is still linked to another
profile in the output (a `record` or `values` link), `false` otherwise.
`dup_group`, `dup_reason`, `dup_keep` and `dup_drop` stay: they tell which kept
profiles had copies, and why. `dedup` drops whole profiles only: repeated levels
inside a profile (`obs_dup`) all stay.

Two streaming passes bound memory regardless of file size.

## Options

Without `markdup`'s columns in the input, these options decide the groups;
give the same values as for `markdup`:

| Option | Default | Meaning |
|--------|---------|---------|
| `--time-format <FMT>` | `%Y-%m-%d` | strftime format applied to `profile_timestamp` for the key |
| `--decimals <N>` | `3` | decimal places `longitude`/`latitude` are rounded to |
| `--round-mode <MODE>` | `round` | `round`, `floor`, `ceil`, or `trunc` |
| `--no-values`, `--values-*`, `--copy-tolerance` | | as in [`markdup`](./markdup.md) |

```bash
# Drop what markdup marked
ctddump dedup marked.parquet deduped.parquet
```
