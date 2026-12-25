// Check which opened files a reload reads again, with an in-memory directory.
import assert from "node:assert/strict";
import { create, fromBinary, toBinary } from "@bufbuild/protobuf";
import {
  BrowserFileLoadPageSchema,
  BrowserSourceAckListSchema,
  type BrowserFile,
} from "../web/proto/snuffler_web_proto/data_pb.js";

// A file on disk, as the File System Access API hands it out.
class DiskFile {
  readonly kind = "file";
  modified = 1_000;

  constructor(
    readonly name: string,
    public content: string
  ) {}

  getFile = async (): Promise<File> =>
    new File([this.content], this.name, { lastModified: this.modified });

  write(content: string): void {
    this.content = content;
    this.modified += 1_000;
  }
}

const recording = new DiskFile("2024.001.mseed", "samples");
const readme = new DiskFile("README.txt", "prose");
const directory = {
  async *entries() {
    for (const file of [recording, readme]) yield [file.name, file];
  },
};
Object.assign(globalThis, {
  window: { showDirectoryPicker: async () => directory, showOpenFilePicker: async () => [] },
});
const files: {
  openDirectory(): Promise<Uint8Array>;
  reloadFiles(): Promise<Uint8Array>;
  acknowledgeSources(bytes: Uint8Array): void;
} = await import(new URL("../web/browser_files.ts", import.meta.url).href);

const read = async (page: Promise<Uint8Array>): Promise<BrowserFile[]> =>
  fromBinary(BrowserFileLoadPageSchema, await page).files;
const names = (read: BrowserFile[]): string[] => read.map((file) => file.name);
// What Rust answers for a file whose traces Python holds.
const acknowledge = ({ sourceId, lastModified }: BrowserFile): void =>
  files.acknowledgeSources(
    toBinary(
      BrowserSourceAckListSchema,
      create(BrowserSourceAckListSchema, { sources: [{ sourceId, lastModified }] })
    )
  );

const opened = await read(files.openDirectory());
assert.deepEqual(names(opened), ["2024.001.mseed", "README.txt"]);
const [loaded] = opened;
assert.ok(loaded);
acknowledge(loaded);

// Nothing changed on disk, and the file that is no recording is not offered again.
assert.deepEqual(names(await read(files.reloadFiles())), []);

// Only the recording is read again after a change, until that version has loaded too.
recording.write("more samples");
readme.write("more prose");
const [changed] = await read(files.reloadFiles());
assert.equal(changed?.name, "2024.001.mseed");
assert.deepEqual(names(await read(files.reloadFiles())), ["2024.001.mseed"]);
acknowledge(changed);
assert.deepEqual(names(await read(files.reloadFiles())), []);

console.log("all browser-file reload checks passed");
