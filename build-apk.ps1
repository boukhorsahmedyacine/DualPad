$ErrorActionPreference = 'Stop'

$jdk = if ($env:JAVA_HOME) { $env:JAVA_HOME } elseif (Test-Path 'C:\Program Files\Java\jdk-21') { 'C:\Program Files\Java\jdk-21' } else { Split-Path (Split-Path (Get-Command javac.exe).Source) }
$sdk = if ($env:ANDROID_HOME) { $env:ANDROID_HOME } elseif ($env:ANDROID_SDK_ROOT) { $env:ANDROID_SDK_ROOT } else { 'C:\Android\Sdk' }
$bt = "$sdk\build-tools\35.0.0"
$androidJar = "$sdk\platforms\android-34\android.jar"
$zxingJar = if ($env:ZXING_JAR) { $env:ZXING_JAR } else { 'C:\Android\libs\zxing-core-3.5.3.jar' }
$keystore = if ($env:DUALPAD_KEYSTORE) { $env:DUALPAD_KEYSTORE } elseif (Test-Path 'C:\Android\dualpad.jks') { 'C:\Android\dualpad.jks' } else { Join-Path $PSScriptRoot 'dualpad.jks' }
$ksPass = if ($env:DUALPAD_KEYSTORE_PASS) { $env:DUALPAD_KEYSTORE_PASS } else { 'dualpad123' }

$env:JAVA_HOME = $jdk
$env:PATH = "$jdk\bin;$bt;$env:PATH"

$projDir = $PSScriptRoot
$tempRoot = if ($env:TEMP -and ($env:TEMP -notmatch '[^\x00-\x7F]')) { $env:TEMP } else { Join-Path $env:SystemDrive 'Temp' }
$work = Join-Path $tempRoot 'build-dualpad'
if (Test-Path $work) { Remove-Item -Recurse -Force $work }
New-Item -ItemType Directory -Force "$work\gen", "$work\classes", "$work\dex" | Out-Null

# Copy Android project into pure ASCII temp path for aapt2/d8 safety
Copy-Item -Recurse -Force "$projDir\android\*" $work

Push-Location $work
try {
  Write-Host '[1/6] Compiling resources (aapt2)...'
  & "$bt\aapt2.exe" compile --dir res -o res.zip
  if ($LASTEXITCODE -ne 0) { throw 'aapt2 compile failed' }

  Write-Host '[2/6] Linking resources & manifest...'
  & "$bt\aapt2.exe" link -o unsigned.apk -I $androidJar --manifest AndroidManifest.xml --java gen res.zip
  if ($LASTEXITCODE -ne 0) { throw 'aapt2 link failed' }

  Write-Host '[3/6] Compiling Java sources (JDK 21 -> Java 11 bytecode)...'
  $javaFiles = @(Get-ChildItem -Recurse -Filter '*.java' -Path 'gen', 'src' | ForEach-Object { $_.FullName })
  & "$jdk\bin\javac.exe" --release 11 -encoding UTF-8 -classpath "$androidJar;$zxingJar" -d classes @javaFiles
  if ($LASTEXITCODE -ne 0) { throw 'javac failed' }

  Write-Host '[4/6] Packing classes & dexing + ZXing (d8)...'
  & "$jdk\bin\jar.exe" cf app-classes.jar -C classes .
  if ($LASTEXITCODE -ne 0) { throw 'jar classes failed' }
  & "$bt\d8.bat" --release --min-api 26 --lib $androidJar --output dex app-classes.jar $zxingJar
  if ($LASTEXITCODE -ne 0) { throw 'd8 failed' }

  Write-Host '[5/6] Packaging classes.dex & aligning APK...'
  & "$jdk\bin\jar.exe" uf unsigned.apk -C dex classes.dex
  if ($LASTEXITCODE -ne 0) { throw 'jar pack failed' }

  & "$bt\zipalign.exe" -f -p 4 unsigned.apk aligned.apk
  if ($LASTEXITCODE -ne 0) { throw 'zipalign failed' }

  if (-not (Test-Path $keystore)) {
    Write-Host "Creating signing keystore at $keystore..."
    & "$jdk\bin\keytool.exe" -genkeypair -v -keystore $keystore -alias dualpad `
      -keyalg RSA -keysize 2048 -validity 10000 `
      -storepass $ksPass -keypass $ksPass `
      -dname "CN=DualPad, OU=Personal, O=DualPad, L=Local, ST=Local, C=US"
    if ($LASTEXITCODE -ne 0) { throw 'keytool failed' }
  }

  Write-Host '[6/6] Signing & verifying DualPad.apk...'
  & "$bt\apksigner.bat" sign --ks $keystore --ks-pass "pass:$ksPass" --ks-key-alias dualpad --out DualPad.apk aligned.apk
  if ($LASTEXITCODE -ne 0) { throw 'apksigner sign failed' }

  & "$bt\apksigner.bat" verify DualPad.apk
  if ($LASTEXITCODE -ne 0) { throw 'apksigner verify failed' }

  Copy-Item -Force "$work\DualPad.apk" "$projDir\DualPad.apk"
  $apkInfo = Get-Item "$projDir\DualPad.apk"
  Write-Host "SUCCESS: Built signed DualPad.apk ($($apkInfo.Length) bytes)"
} finally {
  Pop-Location
}
