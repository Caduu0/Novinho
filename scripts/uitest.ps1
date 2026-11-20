$sig=@"
using System;using System.Runtime.InteropServices;
public class W{
[DllImport("user32.dll")]public static extern bool GetWindowRect(IntPtr h,out RECT r);
[DllImport("user32.dll")]public static extern bool SetCursorPos(int x,int y);
[DllImport("user32.dll")]public static extern void mouse_event(uint f,uint dx,uint dy,uint d,UIntPtr e);
[DllImport("user32.dll")]public static extern bool IsZoomed(IntPtr h);
[DllImport("user32.dll")]public static extern bool IsIconic(IntPtr h);
[DllImport("user32.dll")]public static extern bool SetForegroundWindow(IntPtr h);
[DllImport("user32.dll")]public static extern bool SetProcessDPIAware();
public struct RECT{public int L,T,R,B;}
}
"@
Add-Type $sig; [W]::SetProcessDPIAware()|Out-Null
$script:h=(Get-Process novinho).MainWindowHandle
function Get-Rc{$r=New-Object W+RECT;[W]::GetWindowRect($script:h,[ref]$r)|Out-Null;$r}
function Show-Rc($t){$r=Get-Rc;"$t : $($r.L),$($r.T) -> $($r.R),$($r.B) (w=$($r.R-$r.L) h=$($r.B-$r.T)) zoomed=$([W]::IsZoomed($script:h)) iconic=$([W]::IsIconic($script:h))"}
function Move-Drag($x1,$y1,$x2,$y2){[W]::SetCursorPos($x1,$y1)|Out-Null;Start-Sleep -m 200;[W]::mouse_event(2,0,0,0,[UIntPtr]::Zero);Start-Sleep -m 200
 $n=10;for($i=1;$i -le $n;$i++){[W]::SetCursorPos([int]($x1+($x2-$x1)*$i/$n),[int]($y1+($y2-$y1)*$i/$n))|Out-Null;Start-Sleep -m 30};Start-Sleep -m 200;[W]::mouse_event(4,0,0,0,[UIntPtr]::Zero);Start-Sleep -m 500}
function Click-At($x,$y){[W]::SetCursorPos($x,$y)|Out-Null;Start-Sleep -m 200;[W]::mouse_event(2,0,0,0,[UIntPtr]::Zero);Start-Sleep -m 80;[W]::mouse_event(4,0,0,0,[UIntPtr]::Zero);Start-Sleep -m 600}
