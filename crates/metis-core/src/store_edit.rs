//! Edits the Android app offers that the desktop doesn't (yet): renaming and
//! deleting projects, sections and labels. Deletions follow the schema's
//! `ON DELETE CASCADE` rules: a project takes its sections, tasks and
//! sub-projects with it; a section its tasks; a label only its tags.

use anyhow::{Result, bail};
use rusqlite::params;

use crate::store::{Id, Store};

impl Store {
    pub fn update_project(
        &mut self,
        id: Id,
        name: &str,
        emoji: &str,
        color: &str,
        description: &str,
    ) -> Result<()> {
        let Some(p) = self.project(id) else {
            bail!("project {id} not found")
        };
        // The Inbox keeps its name; it is found by `is_inbox`, but its name is
        // what imports and backups match on.
        let name = if p.is_inbox {
            p.name.clone()
        } else {
            name.to_string()
        };
        self.conn.execute(
            "UPDATE projects SET name=?2, emoji=?3, color=?4, description=?5 WHERE id=?1",
            params![id, name, emoji, color, description],
        )?;
        self.reload()
    }

    pub fn set_project_favorite(&mut self, id: Id, favorite: bool) -> Result<()> {
        self.conn.execute(
            "UPDATE projects SET is_favorite=?2 WHERE id=?1",
            params![id, favorite],
        )?;
        self.reload()
    }

    pub fn set_project_archived(&mut self, id: Id, archived: bool) -> Result<()> {
        if self.project(id).is_some_and(|p| p.is_inbox) {
            bail!("the Inbox can't be archived");
        }
        self.conn.execute(
            "UPDATE projects SET is_archived=?2 WHERE id=?1",
            params![id, archived],
        )?;
        self.reload()
    }

    /// Delete a project with its sections, tasks and sub-projects. Habits in
    /// it become global; notarizations keep their snapshot.
    pub fn delete_project(&mut self, id: Id) -> Result<()> {
        match self.project(id) {
            None => bail!("project {id} not found"),
            Some(p) if p.is_inbox => bail!("the Inbox can't be deleted"),
            Some(_) => {}
        }
        let tx = self.conn.transaction()?;
        tx.execute(
            "UPDATE habits SET project_id=NULL WHERE project_id=?1",
            [id],
        )?;
        tx.execute("UPDATE teams SET project_id=NULL WHERE project_id=?1", [id])?;
        tx.execute("DELETE FROM projects WHERE id=?1", [id])?;
        tx.commit()?;
        self.reload()?;
        self.reload_habits()
    }

    /// Make `id` a sub-project of `parent` (or a top-level project).
    /// Refuses the Inbox and cycles.
    pub fn set_project_parent(&mut self, id: Id, parent: Option<Id>) -> Result<()> {
        if self.project(id).is_some_and(|p| p.is_inbox) {
            bail!("the Inbox can't be a sub-project");
        }
        if let Some(mut p) = parent {
            if self.project(p).is_some_and(|x| x.is_inbox) {
                bail!("projects can't go under the Inbox");
            }
            loop {
                if p == id {
                    bail!("a project can't be inside itself");
                }
                match self.project(p).and_then(|x| x.parent_id) {
                    Some(up) => p = up,
                    None => break,
                }
            }
        }
        self.conn.execute(
            "UPDATE projects SET parent_id=?2 WHERE id=?1",
            params![id, parent],
        )?;
        self.reload()
    }

    pub fn rename_section(&mut self, id: Id, name: &str) -> Result<()> {
        self.conn
            .execute("UPDATE sections SET name=?2 WHERE id=?1", params![id, name])?;
        self.reload()
    }

    /// Delete a section and its tasks.
    pub fn delete_section(&mut self, id: Id) -> Result<()> {
        self.conn
            .execute("DELETE FROM sections WHERE id=?1", [id])?;
        self.reload()
    }

    pub fn update_label(&mut self, id: Id, name: &str, color: &str) -> Result<()> {
        if self.labels.iter().any(|l| l.id != id && l.name == name) {
            bail!("there is already a label called {name}");
        }
        self.conn.execute(
            "UPDATE labels SET name=?2, color=?3 WHERE id=?1",
            params![id, name, color],
        )?;
        self.reload()
    }

    /// Delete a label; tasks lose the tag.
    pub fn delete_label(&mut self, id: Id) -> Result<()> {
        self.conn.execute("DELETE FROM labels WHERE id=?1", [id])?;
        self.reload()
    }
}

#[cfg(test)]
mod tests {
    use crate::store::NewItem;
    use crate::store::tests::store;

    #[test]
    fn delete_project_takes_its_tasks_and_frees_its_habits() {
        let mut s = store();
        let p = s.add_project("Gone", "", "red").unwrap();
        let sec = s.add_section(p, "S").unwrap();
        let mut new = NewItem::new(p, "task");
        new.section_id = Some(sec);
        let t = s.add_item(new).unwrap();
        let h = s
            .add_habit(&crate::habit::HabitDraft {
                name: "Run".into(),
                weekly_target: 3,
                project_id: Some(p),
                ..Default::default()
            })
            .unwrap();
        s.delete_project(p).unwrap();
        assert!(s.project(p).is_none());
        assert!(s.item(t).is_none());
        assert!(s.section(sec).is_none());
        assert_eq!(s.habit(h).unwrap().project_id, None);
    }

    #[test]
    fn the_inbox_stays() {
        let mut s = store();
        let inbox = s.inbox_id();
        assert!(s.delete_project(inbox).is_err());
        assert!(s.set_project_archived(inbox, true).is_err());
        s.update_project(inbox, "Renamed", "📥", "blue", "d")
            .unwrap();
        assert_eq!(s.project(inbox).unwrap().name, "Inbox");
        assert_eq!(s.project(inbox).unwrap().emoji, "📥");
    }

    #[test]
    fn sub_projects_refuse_cycles() {
        let mut s = store();
        let a = s.add_project("A", "", "red").unwrap();
        let b = s.add_project("B", "", "red").unwrap();
        s.set_project_parent(b, Some(a)).unwrap();
        assert_eq!(s.subprojects(a).len(), 1);
        assert!(s.set_project_parent(a, Some(b)).is_err());
        assert!(s.set_project_parent(a, Some(a)).is_err());
        assert!(s.set_project_parent(a, Some(s.inbox_id())).is_err());
        s.set_project_parent(b, None).unwrap();
        assert!(s.subprojects(a).is_empty());
    }

    #[test]
    fn labels_rename_and_delete() {
        let mut s = store();
        let a = s.add_label("a").unwrap();
        let b = s.add_label("b").unwrap();
        assert!(s.update_label(a, "b", "red").is_err());
        s.update_label(a, "c", "red").unwrap();
        assert_eq!(s.label(a).unwrap().name, "c");
        let mut new = NewItem::new(s.inbox_id(), "t");
        let labels = [b];
        new.labels = &labels;
        let t = s.add_item(new).unwrap();
        s.delete_label(b).unwrap();
        assert!(s.item(t).unwrap().labels.is_empty());
    }
}
