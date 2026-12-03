//! `report` subcommand: summarise a Parquet data file or a YAML header file as a
//! text report (TSV, plain text, or JSON) written to a file or stdout.

pub mod bad_values;
pub mod format;
pub mod parquet;
pub mod summary;
pub mod upcast;
pub mod upcast_plots;
pub mod yaml;
