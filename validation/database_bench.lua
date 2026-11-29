local plugin, project, adapter, library = arg[1], arg[2], arg[3], arg[4]
vim.opt.runtimepath:prepend(plugin)
if adapter then
  vim.opt.runtimepath:prepend(adapter)
  require("scoper.database_worker").install(library)
  require("scoper.cdb").run = function() error("unexpected synchronous cold fallback") end
end
local scoper = require("scoper")
scoper.setup({ project = { root = project } })
assert(scoper.select_database(project .. "/cmake-build-debug/compile_commands.json").persisted)
assert(scoper.add({ "src/hot/**/*.cpp" }).persisted)
assert(scoper.exclude({ "generated" }).persisted)
assert(scoper.toggle().persisted)
local pipeline = require("scoper.pipeline")
local output, detail, done
local started = vim.uv.hrtime()
pipeline._filter_async(function(dir, info) output, detail, done = dir, info, true end, { no_sync = true })
assert(vim.wait(60000, function() return done end, 1))
assert(output, detail)
local cold = (vim.uv.hrtime() - started) / 1e6
started = vim.uv.hrtime()
local warm, _, changed = pipeline.write_filtered_compile_commands()
local elapsed = (vim.uv.hrtime() - started) / 1e6
assert(warm == output and not changed)
if adapter then
  -- The upstream warm probe must discard an untrusted digest before opening
  -- a path. A new cold worker verifies and reuses the immutable object.
  local manifest = vim.fs.dirname(vim.fs.dirname(output)) .. "/.scoper-meta.json"
  local meta = vim.json.decode(table.concat(vim.fn.readfile(manifest), "\n"))
  meta.digest = "../bad"
  assert(vim.fn.writefile({vim.json.encode(meta)}, manifest) == 0)
  done = false
  pipeline._filter_async(function(dir, info) warm, detail, done = dir, info, true end, {no_sync = true})
  assert(vim.wait(60000, function() return done end, 1))
  assert(warm == output, detail)
end
io.write(vim.json.encode({cold_ms=cold, warm_ms=elapsed, output=output}), "\n")
