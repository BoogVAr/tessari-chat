//! Project aggregate: a named group of chats.

use std::time::SystemTime;

use tessari_chat_types::ProjectId;

/// A named group that chats can be organized into.
#[derive(Debug, Clone)]
pub struct ChatProject {
    id: ProjectId,
    name: String,
    created_at: SystemTime,
    updated_at: SystemTime,
}

impl ChatProject {
    /// Opens a new project.
    pub fn new(id: ProjectId, name: impl Into<String>, now: SystemTime) -> Self {
        Self {
            id,
            name: name.into(),
            created_at: now,
            updated_at: now,
        }
    }

    /// Rebuilds an aggregate from stored parts (storage layer conversion).
    pub fn from_parts(
        id: ProjectId,
        name: String,
        created_at: SystemTime,
        updated_at: SystemTime,
    ) -> Self {
        Self {
            id,
            name,
            created_at,
            updated_at,
        }
    }

    /// Project id.
    pub fn id(&self) -> ProjectId {
        self.id
    }

    /// Display name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Sets the display name (validation: non-empty after trim).
    pub fn set_name(&mut self, name: impl Into<String>) -> crate::Result<()> {
        let name = name.into();
        if name.trim().is_empty() {
            return Err(crate::Error::Validation("project name is empty"));
        }
        self.name = name;
        Ok(())
    }

    /// Creation timestamp.
    pub fn created_at(&self) -> SystemTime {
        self.created_at
    }

    /// Last update timestamp (rename or membership change).
    pub fn updated_at(&self) -> SystemTime {
        self.updated_at
    }

    /// Touches `updated_at` after a membership change.
    pub fn touch(&mut self, now: SystemTime) {
        self.updated_at = now;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creates_and_renames() {
        let mut project = ChatProject::new(ProjectId::new(), "Work", SystemTime::now());
        assert_eq!(project.name(), "Work");
        project.set_name("Research").unwrap();
        assert_eq!(project.name(), "Research");
        assert!(project.set_name("  ").is_err());
    }
}
