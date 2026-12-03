# `dedup`

Remove duplicate profiles from a produced **Parquet** data file, keeping one
profile per duplicate group.

```
ctddump dedup [OPTIONS] <src.parquet> <dest.parquet>
```

When the input has [`markdup`](./markdup.md)'s `dup_keep` column, `dedup`
keeps the profiles marked `true` and drops the rest. Otherwise it finds the
groups itself, with the same rules and options as `markdup`, and keeps one
profile per group: the most levels, then the fewest levels with a bad flag,
then the first in the file. Profiles in no group are always kept.

`is_dup` is reset to `false`, since the survivors are unique, so a follow-up
report shows zero duplicates. `dup_group`, `dup_reason` and `dup_keep` stay:
they tell which kept profiles had copies, and why.

Two streaming passes bound memory regardless of file size.

## Options

Without `dup_keep` in the input, these options decide the groups; give the
same values as for `markdup`:

| Option | Default | Meaning |
|--------|---------|---------|
| `--time-format <FMT>` | `%Y-%m-%d` | strftime format applied to `profile_timestamp` for the key |
| `--decimals <N>` | `3` | decimal places `longitude`/`latitude` are rounded to |
| `--round-mode <MODE>` | `round` | `round`, `floor`, `ceil`, or `trunc` |
| `--no-values`, `--values-*` | | as in [`markdup`](./markdup.md) |

```bash
# Keep markdup's choice
ctddump dedup marked.parquet deduped.parquet
```
