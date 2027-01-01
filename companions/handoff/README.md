# Offline project handoff

Choose **Change handoff** from the desktop tools. From source, run `python -I -B -S handoff_window.py` with Python 3.11 or newer and Tkinter. Keep the two Python files together.

1. **Create a package.** Choose separate original and edited copies of a project. Enter an agreed project alias and optionally record Hub work, fence and reservation aliases. Select approved changed files, review their full contents locally, check the diff and save a new `.handoff` file outside both projects.
2. **Transfer privately.** The package is plaintext and contains entire revised files. Keep it and any reverse packages on trusted local storage. Communicate the complete SHA-256 separately through a trusted channel. A digest can detect changed bytes but does not authenticate a sender on its own. Automated checks only catch some sensitive content.
3. **Review or restore.** Enter the trusted digest and project alias. Choose an existing file with the same relative path in the recipient project. Check the destination, diff and exact line endings. Backslashes and tabs are escaped. Confirm exclusive ownership separately, stop other writers, and choose a new reverse package outside the project. Repeat for each approved file.
4. **Recover.** Keep each reverse package and its digest. Open it through the same review tab. Restoration requires the exact applied content. If another writer changed the file, compare the versions manually. An interrupted change can leave a `.handoff-in-progress` directory beside the target. Preserve any `original` there and check the current file and backup before clearing the lock.

The companion reads no Hub state and grants no permissions. Work IDs and reservation aliases are references for the reviewer. Use trusted local folders with no other writers. The cooperative lock cannot prevent external editors or scanners from touching files. Only text content is transferred. Do not use this for files requiring custom permissions, ownership, streams, extended attributes or other metadata.

Only existing, nonempty UTF-8 project text in supported formats is eligible. The limits are 32 files, 192 KiB each and 1 MiB total. No creation, deletion, renaming, binary assets, hidden files, linked destinations or automatic application. Keep scripts and their editors idle while reviewing.
