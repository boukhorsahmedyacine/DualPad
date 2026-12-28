param(
  [switch]$DevSign,
  [string]$OutPath = ""
)

$ErrorActionPreference = 'Stop'

function Resolve-Tool([string]$explicit, [string]$fallback, [string]$label) {
  if ($explicit -and (Test-Path -LiteralPath $explicit)) { return $explicit }
  if ($fallback -and (Test-Path -LiteralPath $fallback)) { return $fallback }
  throw "Missing $label. Checked '$explicit' and '$fallback'."
}

$jdk = if ($env:JAVA_HOME) { $env:JAVA_HOME }
  elseif (Test-Path 'C:\Program Files\Java\jdk-21') { 'C:\Program Files\Java\jdk-21' }
  else {
    $javacCmd = Get-Command javac.exe -ErrorAction SilentlyContinue
    if (-not $javacCmd) { throw 'JDK 21 (javac.exe) not found. Set JAVA_HOME.' }
    Split-Path (Split-Path $javacCmd.Source)
  }

$sdk = if ($env:ANDROID_HOME) { $env:ANDROID_HOME }
  elseif ($env:ANDROID_SDK_ROOT) { $env:ANDROID_SDK_ROOT }
  else { 'C:\Android\Sdk' }

$bt = Join-Path $sdk 'build-tools\35.0.0'
$androidJar = Resolve-Tool (Join-Path $sdk 'platforms\android-34\android.jar') '' 'Android Platform 34 android.jar'
$aapt2 = Resolve-Tool (Join-Path $bt 'aapt2.exe') '' 'aapt2.exe'
$d8 = Resolve-Tool (Join-Path $bt 'd8.bat') '' 'd8.bat'
$zipalign = Resolve-Tool (Join-Path $bt 'zipalign.exe') '' 'zipalign.exe'
$apksigner = Resolve-Tool (Join-Path $bt 'apksigner.bat') '' 'apksigner.bat'
$javac = Resolve-Tool (Join-Path $jdk 'bin\javac.exe') '' 'javac.exe'
$jar = Resolve-Tool (Join-Path $jdk 'bin\jar.exe') '' 'jar.exe'
$keytool = Resolve-Tool (Join-Path $jdk 'bin\keytool.exe') '' 'keytool.exe'
$zxingJar = Resolve-Tool $env:ZXING_JAR 'C:\Android\libs\zxing-core-3.5.3.jar' 'ZXing core JAR (set ZXING_JAR)'

$projDir = $PSScriptRoot
if ($OutPath -and -not [System.IO.Path]::IsPathRooted($OutPath)) {
  $OutPath = [System.IO.Path]::GetFullPath((Join-Path (Get-Location).Path $OutPath))
}
$work = Join-Path ([System.IO.Path]::GetTempPath()) ("dualpad-apk-build-" + [System.Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Force "$work\gen", "$work\classes", "$work\dex" | Out-Null

try {
  Copy-Item -Recurse -Force (Join-Path $projDir 'android\*') $work
  Push-Location $work
  try {
    Write-Host '[1/6] Compiling resources (aapt2)...'
    & $aapt2 compile --dir 'res' -o 'res.zip'
    if ($LASTEXITCODE -ne 0) { throw 'aapt2 compile failed' }

    Write-Host '[2/6] Linking resources & manifest...'
    & $aapt2 link -o 'unsigned.apk' -I $androidJar --manifest 'AndroidManifest.xml' --java 'gen' 'res.zip'
    if ($LASTEXITCODE -ne 0) { throw 'aapt2 link failed' }

    Write-Host '[3/6] Compiling Java sources (JDK -> Java 11 bytecode)...'
    $javaFiles = @(Get-ChildItem -Recurse -Filter '*.java' -Path 'gen', 'src' | ForEach-Object { $_.FullName })
    & $javac --release 11 -encoding UTF-8 -classpath "$androidJar;$zxingJar" -d 'classes' @javaFiles
    if ($LASTEXITCODE -ne 0) { throw 'javac failed' }

    Write-Host '[4/6] Packing classes & dexing + ZXing (d8)...'
    & $jar cf 'app-classes.jar' -C 'classes' .
    if ($LASTEXITCODE -ne 0) { throw 'jar classes failed' }
    & $d8 --release --min-api 26 --lib $androidJar --output 'dex' 'app-classes.jar' $zxingJar
    if ($LASTEXITCODE -ne 0) { throw 'd8 failed' }

    Write-Host '[5/6] Packaging classes.dex & aligning APK...'
    & $jar uf 'unsigned.apk' -C 'dex' 'classes.dex'
    if ($LASTEXITCODE -ne 0) { throw 'jar pack failed' }

    & $zipalign -f -p 4 'unsigned.apk' 'aligned.apk'
    if ($LASTEXITCODE -ne 0) { throw 'zipalign failed' }
    & $zipalign -c -p 4 'aligned.apk'
    if ($LASTEXITCODE -ne 0) { throw 'zipalign verification failed' }

    $keystore = $env:DUALPAD_KEYSTORE
    $ksPass = $env:DUALPAD_KEYSTORE_PASS
    $ksAlias = if ($env:DUALPAD_KEY_ALIAS) { $env:DUALPAD_KEY_ALIAS } else { 'dualpad' }

    if ($keystore -and $ksPass) {
      if (-not (Test-Path -LiteralPath $keystore)) {
        throw "Configured DUALPAD_KEYSTORE does not exist: $keystore (refusing to overwrite/recreate)"
      }
      $finalName = 'DualPad-v1.1.0-beta.1.apk'
      Write-Host '[6/6] Signing with configured production keystore & verifying...'
      & $apksigner sign --ks $keystore --ks-pass 'env:DUALPAD_KEYSTORE_PASS' --ks-key-alias $ksAlias --out $finalName 'aligned.apk'
      if ($LASTEXITCODE -ne 0) { throw 'apksigner sign failed' }
      & $apksigner verify --verbose $finalName
      if ($LASTEXITCODE -ne 0) { throw 'apksigner verify failed' }
      $signStatus = 'SIGNED (configured keystore)'
    } elseif ($DevSign) {
      $devKs = Join-Path $work 'dev-only.jks'
      $devPass = [System.Guid]::NewGuid().ToString('N')
      $env:DUALPAD_DEV_KS_PASS = $devPass
      $finalName = 'DualPad-v1.1.0-beta.1-dev-signed.apk'
      Write-Host '[6/6] Generating ephemeral DEV-ONLY key and signing (NOT for production)...'
      & $keytool -genkeypair -keystore $devKs -alias dev -keyalg RSA -keysize 2048 -validity 30 `
        -storepass:env DUALPAD_DEV_KS_PASS -keypass:env DUALPAD_DEV_KS_PASS `
        -dname 'CN=DualPad Dev Only, OU=Development, O=DualPad, C=US' | Out-Null
      if ($LASTEXITCODE -ne 0) { throw 'keytool dev key generation failed' }
      & $apksigner sign --ks $devKs --ks-pass 'env:DUALPAD_DEV_KS_PASS' --ks-key-alias dev --out $finalName 'aligned.apk'
      if ($LASTEXITCODE -ne 0) { throw 'apksigner dev sign failed' }
      Remove-Item Env:\DUALPAD_DEV_KS_PASS -ErrorAction SilentlyContinue
      & $apksigner verify --verbose $finalName
      if ($LASTEXITCODE -ne 0) { throw 'apksigner dev verify failed' }
      $signStatus = 'DEV-SIGNED ONLY (ephemeral key; NOT production)'
    } else {
      $finalName = 'DualPad-v1.1.0-beta.1-unsigned.apk'
      Copy-Item -Force 'aligned.apk' $finalName
      Write-Host '[6/6] No signing credentials provided; produced aligned UNSIGNED APK.'
      $signStatus = 'UNSIGNED (set DUALPAD_KEYSTORE + DUALPAD_KEYSTORE_PASS to sign)'
    }

    $dest = if ($OutPath) { $OutPath } else { Join-Path $projDir $finalName }
    $destDir = Split-Path -Parent $dest
    if ($destDir -and -not (Test-Path -LiteralPath $destDir)) {
      New-Item -ItemType Directory -Force $destDir | Out-Null
    }
    Copy-Item -Force (Join-Path $work $finalName) $dest
    $info = Get-Item -LiteralPath $dest
    $sha = (Get-FileHash -Algorithm SHA256 -LiteralPath $dest).Hash.ToLowerInvariant()
    Write-Host "SUCCESS: $dest ($($info.Length) bytes) [$signStatus]"
    Write-Host "SHA-256: $sha"
  } finally {
    Pop-Location
  }
} finally {
  Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
}
