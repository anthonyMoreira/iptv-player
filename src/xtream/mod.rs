pub mod client;
pub mod diagnostics;
pub mod models;
pub mod serde_lenient;
pub mod url_parser;

pub use client::{XtreamApiError, XtreamClient, XtreamConnectionOptions};
pub use diagnostics::{
    DiagnosticConclusion, DiagnosticFix, DiagnosticFixAction, DiagnosticReport, DiagnosticSeverity,
    DiagnosticStatus, DiagnosticStep, DiagnosticUpdate,
};
pub use models::*;
pub use url_parser::{XtreamCredentials, XtreamUrlError};
