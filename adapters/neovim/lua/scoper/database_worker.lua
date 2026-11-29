-- Install on the pinned Scoper plugin after adding this adapter to runtimepath.
local M = {}
local script = vim.fs.joinpath(vim.fs.dirname(debug.getinfo(1, "S").source:sub(2)), "database_child.lua")
function M.install(library)
  assert(require("scoper.path").is_absolute(library), "expected an absolute Scoper library path")
  local ffi = require("ffi")
  ffi.cdef("char *scoper_cdb_prepare_v1(const char *, size_t); void scoper_cdb_free_v1(char *);")
  local lib = ffi.load(library)
  assert(lib.scoper_cdb_prepare_v1 and lib.scoper_cdb_free_v1, "Stage 3c worker unavailable")
  local host = assert(package.searchpath and package.searchpath("scoper.cdb", package.path)
    or vim.api.nvim_get_runtime_file("lua/scoper/cdb.lua", false)[1])
  local lsp = require("scoper.lsp")
  local previous = lsp._worker_cmd
  lsp._worker_cmd = function(job, result)
    return { vim.v.progpath, "--clean", "--headless", "-l", script, library,
      vim.fs.dirname(vim.fs.dirname(vim.fs.dirname(host))), job, result }
  end
  return function() lsp._worker_cmd = previous end
end
return M
