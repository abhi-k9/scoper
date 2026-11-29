-- Executes inside the cancellable headless worker process.
local library, host, request, response = arg[1], arg[2], arg[3], arg[4]
vim.opt.runtimepath:prepend(host)
local cdb, util = require("scoper.cdb"), require("scoper.util")
local ffi = require("ffi")
ffi.cdef("char *scoper_cdb_prepare_v1(const char *, size_t); void scoper_cdb_free_v1(char *);")
local lib = ffi.load(library)
local job = vim.json.decode(table.concat(vim.fn.readfile(request), "\n"))
local function current()
  return cdb.same_stamp(job.meta.source, cdb.stamp(job.cc))
end
local stale = { stale_source = true, info = "compilation database changed while preparing" }
local function run()
  if not current() then return stale end
  local input = vim.json.encode({ root = job.root, source = job.cc, cache = job.out_dir,
    snapshot = job.kind == "filter" and { enabled = true, definition = job.scope } or nil })
  local ptr = lib.scoper_cdb_prepare_v1(input, #input)
  local payload = ffi.string(ptr)
  lib.scoper_cdb_free_v1(ptr)
  local reply = vim.json.decode(payload)
  if not current() then return stale end
  if reply.error then return { info = reply.error, reason = "worker_failed" } end
  local r = reply.result
  r.directory = require("scoper.path").normalize(r.directory)
  local stamp = cdb.stamp(r.directory .. "/compile_commands.json")
  if not stamp then return { info = "prepared database is unavailable" } end
  -- The pinned plugin reads this advisory hint on its synchronous warm path.
  -- Serialize native publishers and recheck the captured generation inside
  -- the lock. A busy or abandoned hint lock only costs another cold run.
  local lock = job.out_dir .. "/.scoper-native-meta.lock"
  local fd = vim.uv.fs_open(lock, "wx", 384)
  if fd then
    if current() then
      pcall(util.atomic_write, job.out_dir .. "/.scoper-meta.json",
        { vim.json.encode(vim.tbl_extend("force", job.meta, { out_stamp = stamp,
          digest = r.digest, kept = r.kept, total = r.total })) })
    end
    vim.uv.fs_close(fd)
    vim.uv.fs_unlink(lock)
  end
  if not current() then return stale end
  return { dir = r.directory, context = job.context, source = job.cc, out_stamp = stamp,
    changed = r.digest ~= job.old_digest, reason = r.kind, kept = r.kept, total = r.total,
    info = ("%d/%d entries kept"):format(r.kept, r.total) }
end
local ok, result = pcall(run)
assert(vim.fn.writefile({ vim.json.encode(ok and result or { info = tostring(result),
  reason = "worker_failed" }) }, response) == 0)
