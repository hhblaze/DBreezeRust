# Cargo may place dependencies in separate per-package directories. Ask the
# current build for its exact outputs instead of searching stale deps folders.
function Get-DBreezeRustDependencies {
    param([string[]] $BuildOptions = @())
    $files = cargo build --lib --locked --offline --message-format=json-render-diagnostics @BuildOptions |
        ForEach-Object {
            $item = ConvertFrom-Json -InputObject $_
            if ($item.reason -eq 'compiler-artifact' -and $item.target.name -ne 'dbreeze') {
                $item.filenames | Where-Object { $_ -match '\.(rlib|dll|so|dylib)$' }
            }
        }
    if ($LASTEXITCODE -or !$files) { throw 'Cargo did not produce the DBreeze dependencies' }
    $files | ForEach-Object { "-Ldependency=$([IO.Path]::GetDirectoryName($_))" } | Sort-Object -Unique
}
