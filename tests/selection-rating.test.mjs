import assert from "node:assert/strict";
import fs from "node:fs";
import vm from "node:vm";
import test from "node:test";
import ts from "typescript";
import { ref, computed } from "vue";
import { ActionHistory } from "../src/utils/history.ts";

function loadAppSelection() {
  const source = fs.readFileSync("src/App.vue", "utf8").match(/<script setup lang="ts">([\s\S]*?)<\/script>/)[1];
  const ast = ts.createSourceFile("app.ts", source, ts.ScriptTarget.Latest, true);
  const calls = [];
  const files = ref([
    { id: 1, path: "/a.png", rating: null },
    { id: 2, path: "/b.png", rating: null },
    { id: 3, path: "/c.png", rating: null },
  ]);
  const selectedFile = ref(null);
  const selectedFilePaths = ref(new Set());
  const selectionAnchorPath = ref(null);
  const responsePage = ref([]);
  const context = vm.createContext({
    ref, computed,
    files,
    selectedFile,
    selectedFilePaths,
    selectionAnchorPath,
    get filePathMap() {
      return computed(() => new Map(files.value.map((file) => [file.path, file])));
    },
    get selectedFilesList() {
      return computed(() => {
        const map = context.filePathMap.value;
        return [...selectedFilePaths.value].map((path) => map.get(path)).filter(Boolean);
      });
    },
    t: { value: { history: { rating: "{rating} {count}" } } },
    actionHistory: new ActionHistory(),
    fileDetailsManager: { update() {}, reset() {} },
    curation: { run: async (operation) => {
      if (operation.kind !== "rating") return false;
      const id = context.selectedFile.value?.id;
      if (id == null) return false;
      calls.push(["set_file_rating", { fileId: id, rating: operation.value }]);
      return true;
    }, error: ref("") },
    invoke: async (command, args) => {
      calls.push([command, args]);
      if (command === "search_files_cursor_page") {
        return { items: responsePage.value, total: responsePage.value.length, has_more: false, next_cursor: null };
      }
      if (command === "list_filtered_stacks") return [];
      return null;
    },
    libraryRequestVersion: 0,
    filesLoading: ref(false),
    filesLoadingMore: ref(false),
    error: ref(""),
    galleryHasMore: ref(false),
    galleryTotal: ref(0),
    nextGalleryOffset: ref(0),
    nextGalleryCursor: ref(null),
    stackMap: ref({}),
    expandedStacks: ref(new Set()),
    pendingStackExpansions: new Set(),
    semanticSearchFiles: ref([]),
    rawSimilarityFiles: ref([]),
    similaritySourceFile: ref(null),
    similarityThreshold: ref(0),
    searchQuery: ref(""),
    isSemanticSearch: computed(() => false),
    currentPagedCriteria: () => ({}),
    collapseStackMembers: (x) => x,
    summarizeResultStacks: () => ({}),
    onBatchRate: async (rating) => {
      const checked = context.selectedFilesList.value;
      for (const file of checked) context.fileDetailsManager.update(file.id, { rating });
    },
    notification: { showSuccess() {}, showError() {} },
    document: { activeElement: null, querySelector: () => null },
    isEditableTarget: () => false,
    hasActiveDialog: () => false,
    lightboxFile: ref(null),
    blurNsfw: ref(true),
    revealedNsfw: ref(new Set()),
    onToggleNsfwReveal: () => {},
    onRevealNsfw: () => {},
    onRemaskNsfw: () => {},
    onBatchToggleFavorite: () => {},
    onRemoveMissingSelected: async () => {},
    onBatchTrash: () => {},
    isMissingView: computed(() => false),
    settingsModalOpen: ref(false),
    helpGuideDrawerOpen: ref(false),
    shortcutsHelpModalOpen: ref(false),
    sidebarOpen: ref(true),
    addFolderModalOpen: ref(false),
    inspectorOpen: ref(false),
    compareModalOpen: ref(false),
    updateModalOpen: ref(false),
    dbManagerModalOpen: ref(false),
    modelManagerModalOpen: ref(false),
    promptStatsModalOpen: ref(false),
    filterDrawerOpen: ref(false),
    albumModalOpen: ref(false),
    tagModalOpen: ref(false),
    fileOpModalOpen: ref(false),
    clipModalOpen: ref(false),
    onboardingModalOpen: ref(false),
    smartFolderModalOpen: ref(false),
    eagleImportModalOpen: ref(false),
    folderTagsTarget: ref(null),
    loraModalOpen: ref(false),
  });
  for (const name of [
    "beginGalleryRequest",
    "reconcilePrimarySelection",
    "resolvePrimarySelection",
    "onFileSelected",
    "toggleSelectFile",
    "onSelectAll",
    "onClearSelection",
    "onToggleAll",
    "handleWindowKeyDown",
    "ratePrimaryFile",
    "loadFiles",
    "applySimilarityFilter",
    "onBatchRate",
  ]) {
    const fn = ast.statements.find((node) => ts.isFunctionDeclaration(node) && node.name?.text === name);
    assert.ok(fn, `missing ${name}`);
    vm.runInContext(ts.transpile(fn.getText(ast), { target: ts.ScriptTarget.ESNext }), context);
  }
  return { context, files, selectedFile, selectedFilePaths, selectionAnchorPath, calls, responsePage };
}

test("keyboard rating follows the checked selection after Ctrl-clicking the primary out", () => {
  const { context, files, selectedFilePaths, calls } = loadAppSelection();
  const [a, b] = files.value;
  context.onFileSelected(a);
  context.onFileSelected(b, { ctrlKey: true });
  context.onFileSelected(b, { ctrlKey: true });
  assert.deepEqual([...selectedFilePaths.value], [a.path]);
  context.handleWindowKeyDown({
    key: "4", ctrlKey: false, metaKey: false, altKey: false, shiftKey: false,
    defaultPrevented: false, target: null, preventDefault() { this.defaultPrevented = true; },
  });
  assert.equal(calls.at(-1)[0], "set_file_rating");
  assert.equal(calls.at(-1)[1].fileId, a.id);
  assert.equal(calls.at(-1)[1].rating, 4);
});

test("keyboard commands stop when a filter leaves no visible checked or primary row", () => {
  const { context, files, selectedFile, selectedFilePaths, calls } = loadAppSelection();
  const [a, b] = files.value;
  context.onFileSelected(a);
  context.onFileSelected(b, { ctrlKey: true });
  files.value = [];
  context.reconcilePrimarySelection();
  assert.equal(selectedFile.value, null);
  assert.equal(selectedFilePaths.value.size, 2);
  context.handleWindowKeyDown({
    key: "4", ctrlKey: false, metaKey: false, altKey: false, shiftKey: false,
    defaultPrevented: false, target: null, preventDefault() { this.defaultPrevented = true; },
  });
  context.handleWindowKeyDown({
    key: "f", ctrlKey: false, metaKey: false, altKey: false, shiftKey: false,
    defaultPrevented: false, target: null, preventDefault() { this.defaultPrevented = true; },
  });
  assert.equal(calls.length, 0);
});

test("keyboard rating with multiple visible checks uses only the visible checked files", async () => {
  const { context, files, calls } = loadAppSelection();
  const [a, b, c] = files.value;
  context.onFileSelected(a);
  context.onFileSelected(b, { ctrlKey: true });
  context.onFileSelected(c, { ctrlKey: true });
  files.value = [a, c];
  context.handleWindowKeyDown({
    key: "2", ctrlKey: false, metaKey: false, altKey: false, shiftKey: false,
    defaultPrevented: false, target: null, preventDefault() { this.defaultPrevented = true; },
  });
  await new Promise((done) => setImmediate(done));
  const batchCall = calls.find(([command]) => command === "set_files_rating");
  assert.ok(batchCall, "visible checked files are rated together");
  assert.equal(batchCall[1].rating, 2);
  assert.deepEqual([...batchCall[1].fileIds].sort(), [a.id, c.id]);
});

test("reconciling after results change clears a filtered primary and picks a visible checked file", () => {
  const { context, files, selectedFile, selectedFilePaths } = loadAppSelection();
  const [a, b, c] = files.value;
  context.onFileSelected(a);
  context.onFileSelected(b, { ctrlKey: true });
  context.onFileSelected(c, { ctrlKey: true });
  assert.equal(selectedFile.value.path, c.path);
  files.value = [a, c];
  context.reconcilePrimarySelection();
  assert.equal(selectedFile.value.path, c.path);
  assert.deepEqual([...selectedFilePaths.value], [a.path, b.path, c.path]);
});

test("reconciling when no checked file remains clears the deleted primary", () => {
  const { context, files, selectedFile } = loadAppSelection();
  const [a] = files.value;
  context.onFileSelected(a);
  files.value = files.value.slice(1);
  context.reconcilePrimarySelection();
  assert.equal(selectedFile.value, null);
});

test("loadFiles drops a stale primary at load start and reconciles with the refreshed page", async () => {
  const { context, files, selectedFile, selectedFilePaths, responsePage } = loadAppSelection();
  const [a, b] = files.value;
  context.onFileSelected(a);
  context.onFileSelected(b, { ctrlKey: true });
  responsePage.value = [{ id: 2, path: b.path, rating: null }];
  await context.loadFiles();
  assert.equal(selectedFile.value, null);
  assert.equal(selectedFilePaths.value.size, 0);
  assert.equal(files.value.length, 1);
});

test("applySimilarityFilter clears checked paths and reconciles the primary with visible matches", () => {
  const { context, files, selectedFile, selectedFilePaths, selectionAnchorPath } = loadAppSelection();
  const [a, b, c] = files.value;
  context.onFileSelected(a);
  context.onFileSelected(b, { ctrlKey: true });
  context.rawSimilarityFiles.value = [{ ...b, similarity_score: 90 }];
  context.applySimilarityFilter();
  assert.equal(selectedFile.value.path, b.path);
  assert.equal(selectedFilePaths.value.size, 0);
  assert.equal(selectionAnchorPath.value, null);
});

test("keyboard rating covers the ten-point scale including 10 and clear", () => {
  const { context, files, calls } = loadAppSelection();
  const [a] = files.value;
  context.onFileSelected(a);
  const press = (key, shiftKey = false) => context.handleWindowKeyDown({
    key, shiftKey, ctrlKey: false, metaKey: false, altKey: false,
    defaultPrevented: false, target: null, preventDefault() { this.defaultPrevented = true; },
  });
  press("6");
  assert.equal(calls.at(-1)[1].rating, 6);
  press("8");
  assert.equal(calls.at(-1)[1].rating, 8);
  press("0", true);
  assert.equal(calls.at(-1)[1].rating, 10);
  press("0");
  assert.equal(calls.at(-1)[1].rating, null);
});
