System tests of the original Rename-It! (run by tests/legacy_suite.rs).

Each archive "<name>.7z" contains:
	<name>/filter.rit	Filter applied to the files.
	<name>/before/		Files and folders before renaming.
	<name>/after.ref/	Files and folders as they should be after renaming.

The files of "before" are copied to "after.generated" and renamed like
	RenameIt /x /f filter.rit after.generated /r /a
The result must be identical to "after.ref" (names and contents).
