cmake_minimum_required(VERSION 3.21)
project(keywarden-qt LANGUAGES CXX)

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_AUTOMOC ON)

find_package(Qt6 6.8 REQUIRED COMPONENTS Quick QuickControls2 Network Svg Test)
qt_standard_project_setup(REQUIRES 6.8)

add_library(keywarden-client STATIC
  src/daemon.cpp src/daemon.h
  src/entrymodel.cpp src/entrymodel.h
  src/codemodel.cpp src/codemodel.h
  src/vault.cpp src/vault.h
  src/appearance.cpp src/appearance.h
  src/brands.cpp src/brands.h
  src/wallet.cpp src/wallet.h
  src/emergencykit.cpp src/emergencykit.h)
target_link_libraries(keywarden-client PUBLIC Qt6::Core Qt6::Gui Qt6::Network Qt6::Qml)
target_include_directories(keywarden-client PUBLIC src)

set(QML_FILES Main.qml Theme.qml Icon.qml Badge.qml EntryTile.qml EntryRow.qml SidebarItem.qml
    Rail.qml TreePanel.qml IconBtn.qml Pills.qml Tip.qml QrPopup.qml QrView.qml Toast.qml WalletMain.qml WalletOverview.qml WalletCoin.qml WalletSend.qml WalletStake.qml WalletSwap.qml WalletSign.qml WalletRequest.qml WalletLinks.qml WalletApprovals.qml WalletJournal.qml WalletAdvice.qml WalletGuide.qml WalletSearch.qml WalletReceive.qml WalletFrom.qml WalletCreate.qml WalletSettings.qml WalletSeed.qml WideButton.qml FieldRow.qml DetailPane.qml LockScreen.qml Input.qml Btn.qml Toggle.qml
    GeneratorPopup.qml EditorPane.qml SettingRow.qml Card.qml Entrance.qml Rise.qml Sheet.qml FocusRing.qml RowFill.qml FilePicker.qml FolderPicker.qml Select.qml DatePopup.qml CodesPage.qml SettingsPage.qml Confirm.qml Unlock.qml Launcher.qml HealthPage.qml NamePopup.qml PopMenu.qml PopItem.qml OtpPopup.qml SshPopup.qml PickPopup.qml)
list(TRANSFORM QML_FILES PREPEND qml/)
set_source_files_properties(qml/Theme.qml PROPERTIES QT_QML_SINGLETON_TYPE TRUE)
foreach(file ${QML_FILES})
  # без каталога в имени: файлы модуля видят друг друга по короткому имени
  get_filename_component(name ${file} NAME)
  set_source_files_properties(${file} PROPERTIES QT_RESOURCE_ALIAS ${name})
endforeach()
file(GLOB ICONS RELATIVE ${CMAKE_CURRENT_SOURCE_DIR} icons/*.svg)

qt_add_executable(keywarden-qt src/main.cpp src/iconprovider.cpp src/iconprovider.h)
qt_add_qml_module(keywarden-qt URI Keywarden QML_FILES ${QML_FILES})
qt_add_resources(keywarden-qt icons PREFIX / FILES ${ICONS})
# таблица логотипов общая со старым интерфейсом; в ресурсы идёт распакованной, rcc сожмёт сам
set(BRANDS ${CMAKE_CURRENT_BINARY_DIR}/brands.tsv)
add_custom_command(OUTPUT ${BRANDS}
  COMMAND gzip -dc ${CMAKE_CURRENT_SOURCE_DIR}/assets/brands.tsv.gz > ${BRANDS}
  DEPENDS ${CMAKE_CURRENT_SOURCE_DIR}/assets/brands.tsv.gz VERBATIM)
set_source_files_properties(${BRANDS} PROPERTIES QT_RESOURCE_ALIAS brands.tsv)
qt_add_resources(keywarden-qt brands PREFIX / FILES ${BRANDS})

# переводы окон: locales/<язык>.json, ключ это русская строка из кода
file(GLOB CATALOGS RELATIVE ${CMAKE_CURRENT_SOURCE_DIR} locales/*.json)
qt_add_resources(keywarden-qt locales PREFIX / FILES ${CATALOGS})
target_link_libraries(keywarden-qt PRIVATE keywarden-client Qt6::Quick Qt6::QuickControls2 Qt6::Svg)

# окна поверх всего (подтверждение, разблокировка) на Wayland возможны только через layer-shell;
# без библиотеки они открываются обычными окнами
find_package(LayerShellQt QUIET)
if(LayerShellQt_FOUND)
  target_link_libraries(keywarden-qt PRIVATE LayerShellQt::Interface)
  target_compile_definitions(keywarden-qt PRIVATE KEYWARDEN_LAYER_SHELL)
endif()

enable_testing()
qt_add_executable(entrymodel-test tests/entrymodel_test.cpp)
target_link_libraries(entrymodel-test PRIVATE keywarden-client Qt6::Test)
add_test(NAME entrymodel COMMAND entrymodel-test)
set_tests_properties(entrymodel PROPERTIES ENVIRONMENT QT_QPA_PLATFORM=offscreen)
# против настоящей службы: запускается скриптом scripts/e2e-qt.sh, в ctest не входит
qt_add_executable(vault-e2e tests/vault_e2e.cpp)
target_link_libraries(vault-e2e PRIVATE keywarden-client Qt6::Test)
find_package(Python3 COMPONENTS Interpreter)
if(Python3_FOUND)
  add_test(NAME translations COMMAND Python3::Interpreter ${CMAKE_CURRENT_SOURCE_DIR}/../scripts/qt-i18n.py)
endif()
