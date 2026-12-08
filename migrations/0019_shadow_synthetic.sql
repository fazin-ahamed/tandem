-- Whether the model behind a shadow revision was trained on made-up data. Such a figure proves the pipeline
-- runs and says nothing about anyone's work, so a reader is told.
ALTER TABLE shadow_ledger_releases ADD COLUMN synthetic_model boolean NOT NULL DEFAULT false;
