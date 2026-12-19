//! [`Workspace`] — the in-memory aggregate root holding every note,
//! notebook and tag, plus the indices needed to answer the UI's common
//! queries without a linear scan.
//!
//! `aletheia-storage::Store` loads a `Workspace` from SQLite on startup and
//! keeps it as the in-memory source of truth for the running app; all
//! mutations go through `Workspace` first (so invariants like "no cycles in
//! the notebook tree" are enforced in one place) and are then persisted by
//! the storage layer. `aletheia-ui` never talks to SQLite directly — it
//! only ever sees a `Workspace`.

use crate::error::{CoreError, CoreResult};
use crate::ids::{NoteId, NotebookId, TagId};
use crate::note::Note;
use crate::notebook::Notebook;
use crate::tag::Tag;
use std::collections::HashMap;

#[derive(Clone, Debug, Default)]
pub struct Workspace {
    notes: HashMap<NoteId, Note>,
    notebooks: HashMap<NotebookId, Notebook>,
    tags: HashMap<TagId, Tag>,
}

impl Workspace {
    pub fn new() -> Self {
        Self::default()
    }

    /// Bulk-load, used by `aletheia-storage` right after reading all rows
    /// out of SQLite. Does *not* re-validate tree invariants (storage is
    /// trusted to already contain a valid tree, written by this same
    /// codebase); use [`Self::set_notebook_parent`] for mutations that need
    /// cycle checking.
    pub fn load(
        notes: impl IntoIterator<Item = Note>,
        notebooks: impl IntoIterator<Item = Notebook>,
        tags: impl IntoIterator<Item = Tag>,
    ) -> Self {
        Self {
            notes: notes.into_iter().map(|n| (n.id, n)).collect(),
            notebooks: notebooks.into_iter().map(|n| (n.id, n)).collect(),
            tags: tags.into_iter().map(|t| (t.id, t)).collect(),
        }
    }

    // --- Notes ---------------------------------------------------------

    pub fn note(&self, id: NoteId) -> CoreResult<&Note> {
        self.notes.get(&id).ok_or(CoreError::NoteNotFound(id))
    }

    pub fn note_mut(&mut self, id: NoteId) -> CoreResult<&mut Note> {
        self.notes.get_mut(&id).ok_or(CoreError::NoteNotFound(id))
    }

    pub fn insert_note(&mut self, note: Note) {
        self.notes.insert(note.id, note);
    }

    pub fn remove_note(&mut self, id: NoteId) -> Option<Note> {
        self.notes.remove(&id)
    }

    pub fn all_notes(&self) -> impl Iterator<Item = &Note> {
        self.notes.values()
    }

    /// Notes explicitly pinned by the user, across every notebook. Backs
    /// the "Quick Access" entry in the far-left rail (see
    /// `aletheia_ui::sidebar::notebook_tree`), which is deliberately *not*
    /// every note — only the ones someone chose to pin stay one click away.
    pub fn pinned_notes(&self) -> impl Iterator<Item = &Note> {
        self.notes.values().filter(|n| n.pinned)
    }

    /// Notes directly inside `notebook_id`. Pass `None` for unfiled notes.
    /// This does *not* recurse into sub-notebooks — the note list panel in
    /// the screenshot (middle column, e.g. selecting "Gen" shows 13 direct
    /// notes) shows exactly one notebook's contents at a time; "Quick
    /// Access" in the far-left rail is the pinned-only view and is
    /// implemented by calling [`Self::pinned_notes`] instead.
    pub fn notes_in(&self, notebook_id: Option<NotebookId>) -> impl Iterator<Item = &Note> {
        self.notes
            .values()
            .filter(move |n| n.notebook_id == notebook_id)
    }

    /// Notes filed in `notebook_id` **or any notebook below it**. Used by
    /// folder-kind entries, whose note list is the union of their subtree.
    pub fn notes_in_subtree(&self, notebook_id: NotebookId) -> impl Iterator<Item = &Note> {
        let mut ids = self.descendant_ids(notebook_id);
        ids.push(notebook_id);
        self.notes
            .values()
            .filter(move |n| n.notebook_id.is_some_and(|nb| ids.contains(&nb)))
    }

    pub fn notes_with_tag(&self, tag: TagId) -> impl Iterator<Item = &Note> {
        self.notes.values().filter(move |n| n.tags.contains(&tag))
    }

    // --- Notebooks -------------------------------------------------------

    pub fn notebook(&self, id: NotebookId) -> CoreResult<&Notebook> {
        self.notebooks
            .get(&id)
            .ok_or(CoreError::NotebookNotFound(id))
    }

    pub fn notebook_mut(&mut self, id: NotebookId) -> CoreResult<&mut Notebook> {
        self.notebooks
            .get_mut(&id)
            .ok_or(CoreError::NotebookNotFound(id))
    }

    pub fn insert_notebook(&mut self, notebook: Notebook) {
        self.notebooks.insert(notebook.id, notebook);
    }

    /// Remove a notebook. Callers must decide what happens to its notes and
    /// child notebooks *before* calling this (re-parent them, or delete
    /// them, or move notes to "unfiled") — this method intentionally does
    /// not cascade, because the right behaviour depends on UI context
    /// (confirmation dialogs, "move contents to parent" etc. live in
    /// `aletheia-ui`).
    pub fn remove_notebook(&mut self, id: NotebookId) -> Option<Notebook> {
        self.notebooks.remove(&id)
    }

    pub fn all_notebooks(&self) -> impl Iterator<Item = &Notebook> {
        self.notebooks.values()
    }

    /// Direct children of `parent`, sorted by `sort_order` then name — this
    /// is exactly what the sidebar tree widget iterates to build each
    /// level (see `aletheia-ui::sidebar::notebook_tree`).
    pub fn child_notebooks(&self, parent: Option<NotebookId>) -> Vec<&Notebook> {
        let mut v: Vec<&Notebook> = self
            .notebooks
            .values()
            .filter(|n| n.parent_id == parent)
            .collect();
        v.sort_by(|a, b| a.sort_order.cmp(&b.sort_order).then(a.name.cmp(&b.name)));
        v
    }

    /// Every notebook below `id` (children, grandchildren, ...), not
    /// including `id` itself.
    pub fn descendant_ids(&self, id: NotebookId) -> Vec<NotebookId> {
        let mut out = Vec::new();
        let mut stack = vec![id];
        while let Some(cur) = stack.pop() {
            for child in self.notebooks.values().filter(|n| n.parent_id == Some(cur)) {
                out.push(child.id);
                stack.push(child.id);
            }
        }
        out
    }

    /// Re-parent a notebook, rejecting the move if it would create a cycle
    /// (moving a notebook under itself or under one of its own
    /// descendants). This is the one place tree-shape invariants are
    /// actually enforced, so drag-and-drop in the sidebar should always go
    /// through this rather than mutating `notebook.parent_id` directly.
    pub fn set_notebook_parent(
        &mut self,
        id: NotebookId,
        new_parent: Option<NotebookId>,
    ) -> CoreResult<()> {
        if Some(id) == new_parent {
            return Err(CoreError::NotebookSelfParent(id));
        }
        if let Some(new_parent_id) = new_parent {
            let mut cursor = Some(new_parent_id);
            while let Some(current) = cursor {
                if current == id {
                    return Err(CoreError::NotebookCycle {
                        child: id,
                        new_parent: new_parent_id,
                    });
                }
                cursor = self.notebooks.get(&current).and_then(|n| n.parent_id);
            }
        }
        self.notebook_mut(id)?.parent_id = new_parent;
        Ok(())
    }

    /// Full ancestor chain, nearest first. Used to render the breadcrumb at
    /// the top of the editor pane (e.g. `Gen` in the screenshot; a nested
    /// note would show something like `NCERT / Geography / Physical`).
    pub fn ancestors(&self, id: NotebookId) -> Vec<&Notebook> {
        let mut out = Vec::new();
        let mut cursor = self.notebooks.get(&id).and_then(|n| n.parent_id);
        while let Some(current) = cursor {
            if let Some(nb) = self.notebooks.get(&current) {
                out.push(nb);
                cursor = nb.parent_id;
            } else {
                break;
            }
        }
        out
    }

    // --- Tags --------------------------------------------------------------

    pub fn tag(&self, id: TagId) -> CoreResult<&Tag> {
        self.tags.get(&id).ok_or(CoreError::TagNotFound(id))
    }

    pub fn insert_tag(&mut self, tag: Tag) {
        self.tags.insert(tag.id, tag);
    }

    pub fn remove_tag(&mut self, id: TagId) -> Option<Tag> {
        // Also detach from any notes referencing it so we never leave a
        // dangling TagId inside a Note's tag set.
        for note in self.notes.values_mut() {
            note.tags.remove(&id);
        }
        self.tags.remove(&id)
    }

    pub fn all_tags(&self) -> impl Iterator<Item = &Tag> {
        self.tags.values()
    }

    pub fn tag_by_name(&self, name: &str) -> Option<&Tag> {
        self.tags
            .values()
            .find(|t| t.name.eq_ignore_ascii_case(name))
    }

    // --- Aggregate stats -----------------------------------------------------

    /// Note count for a notebook, used for the small counters shown next to
    /// each sidebar entry in the screenshot (`Gen 13`, `Arts 5`, `Help 8`,
    /// `Arts 16`, `Politics 21`, ...).
    pub fn note_count(&self, notebook_id: NotebookId) -> usize {
        self.notes_in(Some(notebook_id)).count()
    }

    /// Counter shown in the sidebar: folders count their whole subtree,
    /// plain notebooks only their own notes.
    pub fn display_note_count(&self, notebook_id: NotebookId) -> usize {
        match self.notebook(notebook_id) {
            Ok(nb) if nb.is_folder() => self.notes_in_subtree(notebook_id).count(),
            _ => self.note_count(notebook_id),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ws_with_tree() -> (Workspace, NotebookId, NotebookId, NotebookId) {
        let mut ws = Workspace::new();
        let root = Notebook::new("NCERT", None);
        let geography = Notebook::new("Geography", Some(root.id));
        let physical = Notebook::new("Physical", Some(geography.id));
        let (r, g, p) = (root.id, geography.id, physical.id);
        ws.insert_notebook(root);
        ws.insert_notebook(geography);
        ws.insert_notebook(physical);
        (ws, r, g, p)
    }

    #[test]
    fn child_notebooks_returns_direct_children_only() {
        let (ws, root, geography, _) = ws_with_tree();
        let children = ws.child_notebooks(Some(root));
        assert_eq!(children.len(), 1);
        assert_eq!(children[0].id, geography);
    }

    #[test]
    fn ancestors_walks_up_to_the_root() {
        let (ws, root, geography, physical) = ws_with_tree();
        let chain = ws.ancestors(physical);
        assert_eq!(chain.len(), 2);
        assert_eq!(chain[0].id, geography);
        assert_eq!(chain[1].id, root);
    }

    #[test]
    fn set_notebook_parent_rejects_cycles() {
        let (mut ws, root, _geography, physical) = ws_with_tree();
        // Try to move the root under its own grandchild -> cycle.
        let err = ws.set_notebook_parent(root, Some(physical)).unwrap_err();
        assert!(matches!(err, CoreError::NotebookCycle { .. }));
    }

    #[test]
    fn set_notebook_parent_rejects_self_parenting() {
        let (mut ws, root, ..) = ws_with_tree();
        let err = ws.set_notebook_parent(root, Some(root)).unwrap_err();
        assert!(matches!(err, CoreError::NotebookSelfParent(_)));
    }

    #[test]
    fn note_count_matches_notes_in_notebook() {
        let (mut ws, root, ..) = ws_with_tree();
        ws.insert_note(Note::new("a", Some(root)));
        ws.insert_note(Note::new("b", Some(root)));
        ws.insert_note(Note::new("c", None));
        assert_eq!(ws.note_count(root), 2);
    }

    #[test]
    fn remove_tag_detaches_from_all_notes() {
        let mut ws = Workspace::new();
        let tag = Tag::new("urgent");
        let tag_id = tag.id;
        ws.insert_tag(tag);
        let mut note = Note::new("n", None);
        note.add_tag(tag_id);
        let note_id = note.id;
        ws.insert_note(note);

        ws.remove_tag(tag_id);
        assert!(ws.note(note_id).unwrap().tags.is_empty());
        assert!(ws.tag(tag_id).is_err());
    }
}
