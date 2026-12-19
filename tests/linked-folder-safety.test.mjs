import assert from "node:assert/strict";
import test from "node:test";
import fs from "node:fs/promises";
import { withProductionComponent } from "./helpers/production-component.mjs";
import { nextTick } from "vue";

test("FileOperationModal: guards against moving from or writing into linked folders", async () => {
  const content = await fs.readFile(
    new URL("../src/components/FileOperationModal.vue", import.meta.url),
    "utf8",
  );

  // 1. Excludes or disallows selecting linked folders as destinations
  assert.match(
    content,
    /folder\.folder_type === ['"]link['"]/,
    "Must detect linked folders in folder list",
  );
  assert.match(
    content,
    /:disabled="folder\.folder_type === ['"]link['"]"/,
    "Radio inputs for linked folders must be disabled",
  );
  assert.match(
    content,
    /folder-badge-link/,
    "Linked folders must display a read-only badge indicator",
  );

  // 2. Guards against moving or trashing files originating from linked folders
  assert.match(
    content,
    /hasLinkedSourceFiles/,
    "Must detect if any source file originates from a linked folder",
  );
  assert.match(
    content,
    /isMoveBlocked/,
    "Destructive operations on linked files must be explicitly blocked",
  );
  assert.match(
    content,
    /linkedReadOnlyWarning/,
    "Must display warning banner when moving linked folder files",
  );
});

test("FileOperationModal: previews actual affected files, blocks linked-only selections and filters mixed batches", async () => {
  const folders = [
    { id: 1, folder_type: "link", path: "/linked" },
    { id: 2, folder_type: "managed", path: "/vault" },
  ];
  const linkedFile = { id: 1, folder_id: 1, path: "/linked/a.png" };
  const mixedFiles = [
    linkedFile,
    { id: 2, folder_id: 2, path: "/vault/b.png" },
  ];

  const run = async (files, act) => {
    const calls = [];
    await withProductionComponent(
      "FileOperationModal",
      { open: true, mode: "trash", files, folders },
      async (command, args) => {
        calls.push({ command, args });
        if (command === "plan_file_operation") {
          const linkedOnly = args.filePaths.length === 1;
          return {
            operation: args.operation,
            target_folder_id: args.targetFolderId ?? null,
            allowed_count: linkedOnly ? 0 : 1,
            blocked_count: 1,
            items: linkedOnly
              ? [
                  {
                    path: "/linked/a.png",
                    allowed: false,
                    reason: "linked_source_read_only",
                    affected_files: ["/linked/a.png"],
                    included_sidecars: [],
                    excluded_sidecars: [],
                  },
                ]
              : [
                  {
                    path: "/linked/a.png",
                    allowed: false,
                    reason: "linked_source_read_only",
                    affected_files: ["/linked/a.png"],
                    included_sidecars: [],
                    excluded_sidecars: [],
                  },
                  {
                    path: "/vault/b.png",
                    allowed: true,
                    reason: null,
                    affected_files: ["/vault/b.png", "/vault/b.txt"],
                    included_sidecars: ["/vault/b.txt"],
                    excluded_sidecars: [
                      { path: "/vault/b.json", reason: "ambiguous_sibling_media" },
                    ],
                  },
                ],
          };
        }
        if (command === "trash_files") return args.filePaths.length;
        throw new Error(`unexpected command ${command}`);
      },
      async ({ controls, events, render }) => {
        await nextTick();
        await new Promise((resolve) => setImmediate(resolve));
        await nextTick();
        await act({ calls, controls, events, html: await render() });
      },
    );
  };

  await run(mixedFiles, async ({ calls, controls, events, html }) => {
    assert.match(html, /b\.txt/, "Must list the sidecar that travels with the file");
    assert.match(html, /b\.json/, "Must list the sidecar kept in place");
    assert.match(html, /1 selected item\(s\) in linked folders will be skipped/);
    assert.equal(controls.isMoveBlocked.value, false);
    await controls.handleConfirm();
    const trash = calls.find((call) => call.command === "trash_files");
    assert.deepEqual(
      trash?.args.filePaths,
      ["/vault/b.png"],
      "Only allowed files may be trashed",
    );
    assert.ok(events.some(([name]) => name === "completed"));
  });

  // Linked-only selection disables confirmation and never calls trash.
  await run([linkedFile], async ({ calls, controls, html }) => {
    assert.match(html, /Linked folders are protected against movement and deletion/);
    assert.equal(controls.isMoveBlocked.value, true);
    assert.equal(controls.blockedLinkedCount.value, 1);
    await controls.handleConfirm();
    assert.equal(calls.filter((call) => call.command === "trash_files").length, 0);
  });
});

test("BatchTransformModal: preserves read-only contract for external linked folders", async () => {
  const content = await fs.readFile(
    new URL("../src/components/BatchTransformModal.vue", import.meta.url),
    "utf8",
  );

  // Gating managed vs linked files
  assert.match(content, /const managedFiles = computed/);
  assert.match(content, /const linkedFiles = computed/);
  assert.match(content, /externalLinkNotice/);
});

test("Backend scan and transform contracts enforce read-only linked folder boundaries", async () => {
  const fileOpsContent = await fs.readFile(
    new URL("../crates/omera-scan/src/file_operations.rs", import.meta.url),
    "utf8",
  );
  const transformContent = await fs.readFile(
    new URL("../crates/omera-scan/src/transform.rs", import.meta.url),
    "utf8",
  );

  // 1. file_operations: Move and Trash from linked folder are blocked
  assert.match(
    fileOpsContent,
    /Cannot move .* source is in an external linked folder/,
    "file_operations must block Move from external linked folders",
  );
  assert.match(
    fileOpsContent,
    /Cannot trash .* source is in an external linked folder/,
    "file_operations must block Trash from external linked folders",
  );

  // 1b. file_operations: sidecar ownership is checked before including same-stem files
  assert.match(
    fileOpsContent,
    /looks_like_metadata_sidecar/,
    "file_operations must verify sidecar content before including it",
  );
  assert.match(
    fileOpsContent,
    /ambiguous_sibling_media/,
    "file_operations must leave shared sidecars in place",
  );

  // 2. file_operations: Move or copy into linked folder is blocked
  assert.match(
    fileOpsContent,
    /Destination folder cannot be an external linked folder/,
    "file_operations must block writes into external linked folders",
  );

  // 3. transform: batch transcode skips linked folders
  assert.match(
    transformContent,
    /external_folder_read_only/,
    "transform_library_batch must skip linked folders with external_folder_read_only",
  );
});
