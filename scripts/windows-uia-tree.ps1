param(
    [Parameter(Mandatory = $true)]
    [Int64]$WindowHandle,
    [Parameter(Mandatory = $true)]
    [string]$OutFile
)

$ErrorActionPreference = 'Stop'

try {
    Add-Type -AssemblyName UIAutomationClient
    Add-Type -AssemblyName UIAutomationTypes

    $hwnd = New-Object System.IntPtr -ArgumentList ([long]$WindowHandle)
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($hwnd)
    if ($null -eq $root) {
        throw "AutomationElement.FromHandle returned null for hwnd $WindowHandle"
    }

    $script:nodeCount = 0
    $maxNodes = 1500
    $maxDepth = 12

    function Convert-AutomationElement {
        param(
            [Parameter(Mandatory = $true)]
            [System.Windows.Automation.AutomationElement]$Element,
            [Parameter(Mandatory = $true)]
            [int]$Depth
        )

        if ($script:nodeCount -ge $maxNodes) {
            return [PSCustomObject]@{
                truncated = $true
                reason = "node limit $maxNodes reached"
            }
        }
        $script:nodeCount += 1
        $current = $Element.Current
        $rect = $current.BoundingRectangle
        $children = New-Object System.Collections.ArrayList
        if ($Depth -lt $maxDepth) {
            $found = $Element.FindAll(
                [System.Windows.Automation.TreeScope]::Children,
                [System.Windows.Automation.Condition]::TrueCondition
            )
            foreach ($child in $found) {
                [void]$children.Add((Convert-AutomationElement -Element $child -Depth ($Depth + 1)))
            }
        } elseif ($Element.FindAll([System.Windows.Automation.TreeScope]::Children, [System.Windows.Automation.Condition]::TrueCondition).Count -gt 0) {
            [void]$children.Add([PSCustomObject]@{
                truncated = $true
                reason = "depth limit $maxDepth reached"
            })
        }

        [PSCustomObject]@{
            name = $current.Name
            automationId = $current.AutomationId
            controlType = $current.ControlType.ProgrammaticName
            className = $current.ClassName
            isEnabled = $current.IsEnabled
            isOffscreen = $current.IsOffscreen
            boundingRectangle = [PSCustomObject]@{
                x = $rect.X
                y = $rect.Y
                width = $rect.Width
                height = $rect.Height
            }
            children = $children
        }
    }

    $tree = Convert-AutomationElement -Element $root -Depth 0
    $payload = [PSCustomObject]@{
        schema = 'capture-vector-windows-uia-tree/v1'
        hwnd = $WindowHandle
        nodeCount = $script:nodeCount
        maxNodes = $maxNodes
        maxDepth = $maxDepth
        root = $tree
    }
    $json = $payload | ConvertTo-Json -Depth 32 -Compress
    $outDir = Split-Path -Parent $OutFile
    if ($outDir -and -not (Test-Path $outDir)) {
        New-Item -ItemType Directory -Force -Path $outDir | Out-Null
    }
    $encoding = New-Object System.Text.UTF8Encoding -ArgumentList $false
    [System.IO.File]::WriteAllText($OutFile, $json, $encoding)
    exit 0
} catch {
    Write-Error $_
    exit 3
}
