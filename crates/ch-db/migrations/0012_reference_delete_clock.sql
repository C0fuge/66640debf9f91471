-- Deleting a consumer (including FK cascades) changes the indexed snapshot.
-- Clock metadata is never filesystem, Source, reader or closure authority.
CREATE TRIGGER IF NOT EXISTS managed_ref_row_delete_clock AFTER DELETE ON managed_ref_row
BEGIN
 UPDATE managed_ref_clock SET revision=revision+1 WHERE singleton=1;
END;
