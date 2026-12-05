# A quick bank job at the Fleeca bank of Legion Square, through the live console (the game
# started by launch.ps1, the player free in town): armed guards inside, a bag of cash in the
# back, a getaway car at the kerb, and the police on the way.
$root = Split-Path (Split-Path $PSScriptRoot)
$t = Join-Path $root "target\release\tessera.exe"
function Send([string]$cmd) {
    $r = (& $t send live $cmd) -join "`n"
    if ($r -match "\n  ! |no answer|no mod serves") { Write-Host $r }
    $r
}

# Bank (Fleeca, Legion Square): the door, inside, the back room, the street.
$door = "149.6 -1038.5 29.4"
$guards = @("147.0 -1043.5 29.4", "150.5 -1045.0 29.4", "145.5 -1046.5 29.4", "148.5 -1048.5 29.4")
$cash = "147.8 -1050.0 29.4"
$car = "157.0 -1028.0 29.2"

Write-Host "loading the models..."
Send "model #s_m_m_security_01; model #sultan; model #prop_money_bag_01" | Out-Null

Write-Host "to the bank, armed..."
Send "SET_ENTITY_COORDS me $door false false false true; SET_ENTITY_HEADING me 160.0; GIVE_WEAPON_TO_PED me #WEAPON_CARBINERIFLE 500 false true; GIVE_WEAPON_TO_PED me #WEAPON_PISTOL 200 false false; SET_PED_ARMOUR me 100" | Out-Null

Write-Host "guards..."
foreach ($g in $guards) {
    Send "g = CREATE_PED 26 #s_m_m_security_01 $g 0.0 false true; GIVE_WEAPON_TO_PED `$g #WEAPON_PISTOL 200 false true; SET_PED_ARMOUR `$g 50; SET_PED_ACCURACY `$g 25; TASK_COMBAT_PED `$g me 0 16; SET_PED_KEEP_TASK `$g true" | Out-Null
}
Write-Host "cash, car, alarm..."
Send "CREATE_AMBIENT_PICKUP #PICKUP_MONEY_VARIABLE $cash 0 50000 #prop_money_bag_01 false true" | Out-Null
Send "CREATE_VEHICLE #sultan $car 70.0 false false false; ADD_BLIP_FOR_ENTITY $" | Out-Null
Send "SET_PLAYER_WANTED_LEVEL player 3 false; SET_PLAYER_WANTED_LEVEL_NOW player false" | Out-Null
Write-Host "Go: grab the bag in the back, then the car outside (blip). 3 stars."
