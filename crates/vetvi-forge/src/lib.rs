//! Host identities and review operations. No working directory or checkout required.
//! Only an explicitly chosen server can receive an account credential.
mod checks;
pub use checks::jobs::{JobInfo, RetryScope};
mod cli;
mod client;
mod delivery;
mod device;
pub use delivery::{Delivery, DeliveryStore};
pub use device::DeviceLogin;
mod discussion;
mod drafts;
pub use drafts::{DraftLine, ServerDraft};
mod files;
mod lifecycle;
mod metadata;
pub use metadata::{EditRights, Metadata};
mod project;
mod queue;
mod review;
mod schedule;
pub use schedule::{Schedule, ScheduleOp};
mod suggestions;
pub use suggestions::Suggestion;
#[cfg(test)]
mod tests;
pub use queue::{Detail, Page, Query, Revision, Scope, State, Summary};
pub use review::{Inline, Receipt, Review, Verdict};

pub use checks::{Check, Checks, Commit, Pipeline};
pub use client::{ApiError, Session, Token, User};
pub use discussion::{Conversation, Location, Note, Thread, ThreadRef};
pub use files::{Anchor, Change, File, Line, NoteContext};
pub use lifecycle::{Creation, MergeMethod, MergeResult, ProjectInfo};
pub use project::{Kind, Project, Provider, Remote, Server, Ticket};
