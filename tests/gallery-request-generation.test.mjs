import assert from "node:assert/strict";
import fs from "node:fs";
import vm from "node:vm";
import test from "node:test";
import ts from "typescript";
import { computed, ref } from "vue";

function deferred() {
  let resolve, reject;
  const promise = new Promise((done, fail) => { resolve = done; reject = fail; });
  return { promise, resolve, reject };
}

function loadGalleryRequester() {
  const source = fs.readFileSync("src/App.vue", "utf8").match(/<script setup lang="ts">([\s\S]*?)<\/script>/)[1];
  const ast = ts.createSourceFile("app.ts", source, ts.ScriptTarget.Latest, true);
  const calls = [];
  const responders = new Map();
  const files = ref([]);
  const filesLoading = ref(false);
  const filesLoadingMore = ref(false);
  const galleryHasMore = ref(false);
  const galleryTotal = ref(0);
  const nextGalleryOffset = ref(0);
  const nextGalleryCursor = ref(null);
  const stackMap = ref({});
  const expandedStacks = ref(new Set());
  const semanticSearchFiles = ref([]);
  const rawSimilarityFiles = ref([]);
  const similaritySourceFile = ref(null);
  const similarityThreshold = ref(0);
  const similarityLimit = ref(50);
  const searchQuery = ref("");
  const isSemanticSearch = ref(false);
  const error = ref("");
  const selectedFile = ref(null);
  const selectedFilePaths = ref(new Set());
  const selectionAnchorPath = ref(null);
  const lightboxFile = ref(null);
  const alerts = [];
  const context = vm.createContext({
    ref, computed,
    files, filesLoading, filesLoadingMore, galleryHasMore, galleryTotal,
    nextGalleryOffset, nextGalleryCursor, stackMap, expandedStacks,
    semanticSearchFiles, rawSimilarityFiles, similaritySourceFile, similarityThreshold,
    similarityLimit, searchQuery, isSemanticSearch, error,
    selectedFile, selectedFilePaths, selectionAnchorPath, lightboxFile,
    pendingStackExpansions: new Set(),
    galleryPages: { append: (files, items) => { files.push(...items); return true; } },
    libraryRequestVersion: 0,
    fileDetailsManager: { reset() {} },
    currentPagedCriteria: () => ({}),
    collapseStackMembers: (items) => items,
    summarizeResultStacks: () => ({}),
    reconcilePrimarySelection: () => {},
    resolvePrimarySelection: () => null,
    t: { value: { preview: { noEmbeddingFound: "no embedding" } } },
    alert: (message) => alerts.push(message),
    invoke: async (command, args) => {
      calls.push([command, args]);
      const responder = responders.get(command);
      if (!responder) return [];
      return typeof responder === "function" ? responder(args) : responder.promise;
    },
  });
  for (const name of ["beginGalleryRequest", "loadFiles", "loadMoreFiles", "handleFindSimilar", "applySimilarityFilter"]) {
    const fn = ast.statements.find((node) => ts.isFunctionDeclaration(node) && node.name?.text === name);
    assert.ok(fn, `missing ${name}`);
    vm.runInContext(ts.transpile(fn.getText(ast), { target: ts.ScriptTarget.ESNext }), context);
  }
  const settle = () => new Promise((done) => setImmediate(done));
  return {
    context, responders, calls, alerts, settle,
    files, filesLoading, filesLoadingMore, galleryHasMore, similaritySourceFile,
    rawSimilarityFiles, semanticSearchFiles, error, galleryTotal, nextGalleryOffset,
  };
}

for (const order of ["similar-first", "search-first", "search-response-first", "similar-response-first"]) {
  test(`last gallery intent wins when a text search starts during find-similar (${order})`, async () => {
    const { context, responders, files, filesLoading, similaritySourceFile, settle } = loadGalleryRequester();
    const similar = deferred();
    const search = deferred();
    responders.set("find_similar_to_file", similar);
    responders.set("search_files_cursor_page", search);

    const similarRun = context.handleFindSimilar({ id: 1, path: "/source.png" });
    const searchRun = context.loadFiles();
    assert.equal(filesLoading.value, true);

    const similarItems = [{ file: { id: 9, path: "/older.png" }, score: 0.9 }];
    const searchPage = { items: [{ id: 4, path: "/newer.png" }], total: 1, has_more: false, next_cursor: null };
    if (order === "similar-first") {
      similar.resolve(similarItems);
      await settle();
      assert.equal(filesLoading.value, true, "stale completion must not clear the active request flag");
      search.resolve(searchPage);
    } else if (order === "search-first") {
      search.resolve(searchPage);
      await settle();
      assert.equal(filesLoading.value, false);
      similar.resolve(similarItems);
    } else if (order === "search-response-first") {
      search.resolve(searchPage);
      await settle();
      similar.resolve(similarItems);
    } else {
      similar.resolve(similarItems);
      await settle();
      search.resolve(searchPage);
    }
    await Promise.all([similarRun, searchRun]);

    assert.equal(filesLoading.value, false);
    assert.deepEqual(files.value.map((file) => file.path), ["/newer.png"]);
    assert.equal(similaritySourceFile.value, null);
  });
}

for (const order of ["similar-first", "search-first", "search-response-first", "similar-response-first"]) {
  test(`last gallery intent wins when find-similar starts during a text search (${order})`, async () => {
    const { context, responders, files, filesLoading, similaritySourceFile, settle } = loadGalleryRequester();
    const similar = deferred();
    const search = deferred();
    responders.set("find_similar_to_file", similar);
    responders.set("search_files_cursor_page", search);

    const searchRun = context.loadFiles();
    const similarRun = context.handleFindSimilar({ id: 1, path: "/source.png" });
    assert.equal(filesLoading.value, true);

    const searchPage = { items: [{ id: 4, path: "/newer.png" }], total: 1, has_more: false, next_cursor: null };
    const similarItems = [{ file: { id: 9, path: "/older.png" }, score: 0.9 }];
    if (order === "similar-first") {
      similar.resolve(similarItems);
      await settle();
      search.resolve(searchPage);
    } else if (order === "search-first") {
      search.resolve(searchPage);
      await settle();
      assert.equal(filesLoading.value, true, "stale completion must not clear the active request flag");
      similar.resolve(similarItems);
    } else if (order === "search-response-first") {
      search.resolve(searchPage);
      await settle();
      similar.resolve(similarItems);
    } else {
      similar.resolve(similarItems);
      await settle();
      search.resolve(searchPage);
    }
    await Promise.all([searchRun, similarRun]);

    assert.equal(filesLoading.value, false);
    assert.deepEqual(files.value.map((file) => file.path), ["/older.png"]);
    assert.equal(similaritySourceFile.value?.id, 1);
  });
}

test("starting find-similar retires an in-flight pagination request and its loading state", async () => {
  const { context, responders, files, filesLoading, filesLoadingMore, galleryHasMore, nextGalleryOffset, settle } = loadGalleryRequester();
  files.value = [{ id: 1, path: "/source.png" }];
  galleryHasMore.value = true;
  nextGalleryOffset.value = 1;
  const page = deferred();
  const similar = deferred();
  responders.set("search_files_page", page);
  responders.set("find_similar_to_file", similar);

  const moreRun = context.loadMoreFiles();
  assert.equal(filesLoadingMore.value, true);
  const similarRun = context.handleFindSimilar({ id: 1, path: "/source.png" });
  assert.equal(filesLoadingMore.value, false, "new intent must retire stale pagination spinner");
  assert.equal(filesLoading.value, true);

  page.resolve({ items: [{ id: 2, path: "/stale-page.png" }], total: 2, has_more: false });
  await settle();
  assert.deepEqual(files.value.map((file) => file.path), ["/source.png"], "stale pagination must not append");
  assert.equal(filesLoading.value, true);

  similar.resolve([{ file: { id: 7, path: "/similar.png" }, score: 0.8 }]);
  await Promise.all([moreRun, similarRun]);
  assert.deepEqual(files.value.map((file) => file.path), ["/similar.png"]);
  assert.equal(filesLoading.value, false);
  assert.equal(filesLoadingMore.value, false);
});
