$c = Get-Clipboard -Raw
Write-Output ("长度: " + $c.Length)
Write-Output ("前 40 字符: " + $c.Substring(0, [Math]::Min(40, $c.Length)))
