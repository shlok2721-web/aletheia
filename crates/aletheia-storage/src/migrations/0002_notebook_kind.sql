-- Notebooks can now be plain notebooks or folders (grouping containers).
-- Existing rows are all notebooks.
ALTER TABLE notebooks ADD COLUMN kind TEXT NOT NULL DEFAULT 'notebook';
