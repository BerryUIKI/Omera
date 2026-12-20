import assert from "node:assert/strict";
import fs from "node:fs";
import vm from "node:vm";
import test from "node:test";
import ts from "typescript";
import { computed, ref } from "vue";
import { ActionHistory } from "../src/utils/history.ts";
import { applyCurationChange, useFileCuration } from "../src/utils/file-curation.ts";

const settle = () => new Promise((done) => setImmediate(done));

function loadRatingPath(initialFiles = [
  { id: 1, path: "/a.png", rating: null },
  { id: 2, path: "/b.png", rating: null },
]) {
  const source = fs.readFileSync("src/App.vue", "utf8").match(/<script setup lang="ts">([\s\S]*?)<\/script>/)[1];
  const ast = ts.createSourceFile("app.ts", source, ts.ScriptTarget.Latest, true);
  const calls = [];
  const notifications = [];
  const detailsUpdates = [];
  const library = initialFiles.map((file) => ({ ...file }));
  const backendRatings = new Map(library.map((file) => [file.id, file.rating ?? null]));
  const files = ref(library.map((file) => ({ ...file })));
  const selectedFile = ref(files.value[0]);
  const selectedFilePaths = ref(new Set([files.value[0].path]));
  const lightboxFile = ref(null);
  const selectionAnchorPath = ref(files.value[0].path);
  let selectedGallery = { query: "", filterCount: 0, target: { type: "all" }, sort: "modified_at" };
  const searchQuery = { get value() { return selectedGallery.query ?? ""; } };
  const activeFilterCount = { get value() { return selectedGallery.filterCount ?? 0; } };
  const activeTarget = { get value() { return selectedGallery.target ?? { type: "all" }; } };
  const sortField = { get value() { return selectedGallery.sort ?? "modified_at"; } };
  const galleryContextKey = { get value() { return JSON.stringify(selectedGallery); } };
  let loadFilesCalls = 0;
  let refreshCountsCalls = 0;
  let rejectWrite = false;

  const context = vm.createContext({
    ref,
    computed,
    files,
    selectedFile,
    selectedFilePaths,
    selectionAnchorPath,
    lightboxFile,
    get filePathMap() {
      return computed(() => new Map(files.value.map((file) => [file.path, file])));
    },
    get selectedFilesList() {
      return computed(() => [...selectedFilePaths.value].map((path) => context.filePathMap.value.get(path)).filter(Boolean));
    },
    applyCurationChange,
    searchQuery,
    activeFilterCount,
    activeTarget,
    sortField,
    galleryContextKey,
    error: { value: "" },
    fileDetailsManager: {
      update(id, patch) { detailsUpdates.push([id, patch]); },
      reset() {},
    },
    notification: {
      showSuccess() {},
      showError(message) { notifications.push(message); },
    },
    actionHistory: new ActionHistory(),
    invoke: async (command, args) => {
      calls.push([command, args]);
      if (command === "set_file_rating") {
        if (rejectWrite) throw new Error("rating write rejected");
        backendRatings.set(args.fileId, args.rating ?? null);
        return null;
      }
      return null;
    },
    loadFiles: async () => {
      loadFilesCalls++;
      context.libraryRequestVersion++;
      context.selectedFilePaths.value = new Set();
      context.selectionAnchorPath.value = null;
      context.selectedFile.value = null;
      let next = library.map((file) => ({
        ...file,
        rating: backendRatings.get(file.id) ?? null,
      }));
      if (selectedGallery.minRating != null) {
        next = next.filter((file) => file.rating != null && file.rating >= selectedGallery.minRating);
      }
      if (selectedGallery.sort === "rating") {
        next.sort((a, b) => (b.rating ?? 0) - (a.rating ?? 0));
      }
      files.value = next;
    },
    refreshCounts: async () => { refreshCountsCalls++; },
    loadMoreFiles: async () => assert.fail("unexpected paging"),
    galleryHasMore: ref(false),
    nextGalleryOffset: ref(0),
    nextGalleryCursor: ref(null),
    t: { value: { preview: { noEmbeddingFound: "no embedding" }, history: { rating: "{rating} {count}" } } },
    document: { activeElement: null, querySelector: () => null },
    isEditableTarget: () => false,
    hasActiveDialog: () => false,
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
    libraryRequestVersion: 0,
  });

  for (const name of [
    "beginGalleryRequest",
    "reconcilePrimarySelection",
    "resolvePrimarySelection",
    "onFileSelected",
    "handleWindowKeyDown",
    "ratePrimaryFile",
    "onFileCurated",
    "refreshScopedGalleryMutation",
    "onBatchRate",
  ]) {
    const fn = ast.statements.find((node) => ts.isFunctionDeclaration(node) && node.name?.text === name);
    assert.ok(fn, `missing ${name}`);
    vm.runInContext(ts.transpile(fn.getText(ast), { target: ts.ScriptTarget.ESNext }), context);
  }

  context.curation = useFileCuration(
    () => selectedFile.value,
    context.onFileCurated,
    (command, args) => context.invoke(command, args),
  );

  return {
    context,
    files,
    selectedFile,
    selectedFilePaths,
    selectionAnchorPath,
    notifications,
    calls,
    detailsUpdates,
    loadFilesCalls: () => loadFilesCalls,
    refreshCountsCalls: () => refreshCountsCalls,
    setGallery: (gallery) => {
      selectedGallery = {
        query: "",
        filterCount: 0,
        target: { type: "all" },
        sort: "modified_at",
        ...gallery,
      };
    },
    setRejectWrite: (value) => { rejectWrite = value; },
  };
}

function pressKey(context, key) {
  context.handleWindowKeyDown({
    key,
    ctrlKey: false,
    metaKey: false,
    altKey: false,
    shiftKey: false,
    defaultPrevented: false,
    target: null,
    preventDefault() { this.defaultPrevented = true; },
  });
}

test("single keyboard rating awaits the shared curation command before publishing", async () => {
  const { context, files, selectedFile, calls, detailsUpdates, notifications } = loadRatingPath();
  const originalInvoke = context.invoke;
  let releaseWrite;
  context.invoke = (command, args) => {
    if (command !== "set_file_rating") return originalInvoke(command, args);
    calls.push([command, args]);
    return new Promise((resolve, reject) => {
      releaseWrite = () => originalInvoke(command, args).then(resolve, reject);
    });
  };

  pressKey(context, "4");
  assert.deepEqual(calls, [["set_file_rating", { fileId: 1, rating: 4 }]]);
  assert.equal(files.value[0].rating, null, "local state must not change before the write resolves");
  assert.equal(selectedFile.value.rating, null);
  assert.equal(detailsUpdates.length, 0);

  releaseWrite();
  await settle();
  assert.equal(files.value[0].rating, 4);
  assert.equal(selectedFile.value.rating, 4);
  assert.deepEqual(detailsUpdates, [[1, { rating: 4 }]]);
  assert.deepEqual(notifications, []);
});

test("rejected keyboard rating never publishes a phantom score or refreshes the gallery", async () => {
  const {
    context,
    files,
    selectedFile,
    notifications,
    detailsUpdates,
    loadFilesCalls,
    refreshCountsCalls,
    setRejectWrite,
    setGallery,
  } = loadRatingPath();
  setGallery({ minRating: 4, filterCount: 1 });
  setRejectWrite(true);

  await context.ratePrimaryFile(files.value[0], 5);
  await settle();

  assert.equal(files.value[0].rating, null);
  assert.equal(selectedFile.value.rating, null);
  assert.match(notifications.at(-1), /rating write rejected/);
  assert.equal(detailsUpdates.length, 0);
  assert.equal(loadFilesCalls(), 0);
  assert.equal(refreshCountsCalls(), 0);
});

test("successful keyboard rating refreshes scoped views and only updates counts elsewhere", async () => {
  for (const gallery of [
    { query: "cat" },
    { filterCount: 1 },
    { target: { type: "favorites" } },
    { target: { type: "nsfw" } },
    { sort: "rating" },
  ]) {
    const { context, files, loadFilesCalls, refreshCountsCalls, setGallery } = loadRatingPath();
    setGallery(gallery);
    await context.ratePrimaryFile(files.value[0], 3);
    await settle();
    assert.equal(files.value[0].rating, 3);
    assert.ok(loadFilesCalls() > 0, `scoped refresh expected for ${JSON.stringify(gallery)}`);
    assert.ok(refreshCountsCalls() > 0, `counts refresh expected for ${JSON.stringify(gallery)}`);
  }

  const { context, files, loadFilesCalls, refreshCountsCalls } = loadRatingPath();
  await context.ratePrimaryFile(files.value[0], 3);
  await settle();
  assert.equal(files.value[0].rating, 3);
  assert.equal(loadFilesCalls(), 0, "unscoped rating must not reload the gallery");
  assert.equal(refreshCountsCalls(), 1);
});

test("successful keyboard rating removes an item that no longer matches the rating filter", async () => {
  const {
    context,
    files,
    selectedFile,
    selectedFilePaths,
    selectionAnchorPath,
    loadFilesCalls,
    refreshCountsCalls,
    setGallery,
    calls,
  } = loadRatingPath([
    { id: 1, path: "/a.png", rating: 4 },
    { id: 2, path: "/b.png", rating: 4 },
  ]);
  setGallery({ minRating: 4, filterCount: 1, sort: "rating" });

  pressKey(context, "2");
  await settle();

  assert.deepEqual(calls.find(([command]) => command === "set_file_rating"), [
    "set_file_rating",
    { fileId: 1, rating: 2 },
  ]);
  assert.deepEqual(files.value.map((file) => file.path), ["/b.png"]);
  assert.equal(selectedFile.value, null);
  assert.equal(selectedFilePaths.value.size, 0);
  assert.equal(selectionAnchorPath.value, null);
  assert.equal(loadFilesCalls(), 1);
  assert.equal(refreshCountsCalls(), 1);
});
