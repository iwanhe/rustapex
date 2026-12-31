prompt --application/set_environment
set define off verify off feedback off
whenever sqlerror exit sql.sqlcode rollback
--------------------------------------------------------------------------------
--
-- Synthetic Oracle APEX export for the RustAPEX migration analyzer (E13-002).
-- Written by hand for tests and docs: it is not taken from a real application
-- and is never meant to be installed.
--
--   Application: 100 - Asset Register (synthetic)
--
--------------------------------------------------------------------------------
prompt APPLICATION 100 - Asset Register
begin
wwv_flow_imp.import_begin (
 p_version_yyyy_mm_dd=>'2023.10.31'
,p_release=>'23.2.0'
,p_default_workspace_id=>1000000000000001
,p_default_application_id=>100
,p_default_id_offset=>0
,p_default_owner=>'ASSETS'
);
end;
/
prompt --application/create_application
begin
wwv_flow_imp.create_flow(
 p_id=>wwv_flow.g_flow_id
,p_owner=>nvl(wwv_flow_application_install.get_schema,'ASSETS')
,p_name=>nvl(wwv_flow_application_install.get_application_name,'Asset Register')
,p_alias=>nvl(wwv_flow_application_install.get_application_alias,'ASSETS')
,p_page_view_logging=>'YES'
,p_authentication_id=>wwv_flow_imp.id(2000000000000001)
,p_flow_language=>'en'
);
end;
/
prompt --application/shared_components/navigation/lists/navigation_menu
begin
wwv_flow_imp_shared.create_list(
 p_id=>wwv_flow_imp.id(2000000000000010)
,p_name=>'Navigation Menu'
,p_list_status=>'PUBLIC'
);
wwv_flow_imp_shared.create_list_item(
 p_id=>wwv_flow_imp.id(2000000000000011)
,p_list_item_display_sequence=>10
,p_list_item_link_text=>'Assets'
,p_list_item_link_target=>'f?p=&APP_ID.:10:&SESSION.::&DEBUG.:::'
);
end;
/
prompt --application/shared_components/logic/application_items/g_department
begin
wwv_flow_imp_shared.create_flow_item(
 p_id=>wwv_flow_imp.id(2000000000000020)
,p_name=>'G_DEPARTMENT'
,p_protection_level=>'I'
);
end;
/
prompt --application/shared_components/logic/application_processes/set_department
begin
wwv_flow_imp_shared.create_flow_process(
 p_id=>wwv_flow_imp.id(2000000000000021)
,p_process_sequence=>1
,p_process_point=>'AFTER_LOGIN'
,p_process_type=>'NATIVE_PLSQL'
,p_process_name=>'Set department'
,p_process_sql_clob=>wwv_flow_string.join(wwv_flow_t_varchar2(
'select department into :G_DEPARTMENT',
'  from staff where username = :APP_USER;'))
);
end;
/
prompt --application/shared_components/user_interface/lovs/locations
begin
wwv_flow_imp_shared.create_list_of_values(
 p_id=>wwv_flow_imp.id(2000000000000030)
,p_lov_name=>'LOCATIONS'
,p_source_type=>'TABLE'
,p_location=>'LOCAL'
,p_query_table=>'LOCATIONS'
,p_return_column_name=>'CODE'
,p_display_column_name=>'NAME'
);
wwv_flow_imp_shared.create_list_of_values(
 p_id=>wwv_flow_imp.id(2000000000000031)
,p_lov_name=>'MY_ASSETS'
,p_source_type=>'FUNC_BODY_RETURNING_SQL'
,p_lov_query=>'return ''select name d, asset_no r from assets where owner = '''''' || v(''APP_USER'') || '''''''';'
);
wwv_flow_imp_shared.create_list_of_values(
 p_id=>wwv_flow_imp.id(2000000000000032)
,p_lov_name=>'STATUSES'
,p_lov_query=>'.'||wwv_flow_imp.id(2000000000000032)||'.'
,p_location=>'STATIC'
);
end;
/
prompt --application/shared_components/security/authorizations/is_asset_admin
begin
wwv_flow_imp_shared.create_security_scheme(
 p_id=>wwv_flow_imp.id(2000000000000040)
,p_name=>'Is asset admin'
,p_scheme_type=>'NATIVE_FUNCTION_BODY'
,p_attribute_01=>'return apex_acl.has_user_role(p_role_static_id => ''ASSET_ADMIN'');'
,p_caching=>'BY_USER_BY_SESSION'
);
wwv_flow_imp_shared.create_acl_role(
 p_id=>wwv_flow_imp.id(2000000000000041)
,p_static_id=>'ASSET_ADMIN'
,p_name=>'Asset administrator'
);
end;
/
prompt --application/shared_components/security/authentications/apex_accounts
begin
wwv_flow_imp_shared.create_authentication(
 p_id=>wwv_flow_imp.id(2000000000000001)
,p_name=>'Oracle APEX Accounts'
,p_scheme_type=>'NATIVE_APEX_ACCOUNTS'
,p_use_secure_cookie_yn=>'N'
);
end;
/
prompt --application/shared_components/user_interface/themes
begin
wwv_flow_imp_shared.create_theme(
 p_id=>wwv_flow_imp.id(2000000000000050)
,p_theme_id=>42
,p_theme_name=>'Universal Theme'
);
wwv_flow_imp_shared.create_template(
 p_id=>wwv_flow_imp.id(2000000000000051)
,p_theme_id=>42
,p_name=>'Standard'
);
end;
/
prompt --application/shared_components/plugins/region_type/com_example_gauge
begin
wwv_flow_imp_shared.create_plugin(
 p_id=>wwv_flow_imp.id(2000000000000060)
,p_plugin_type=>'REGION TYPE'
,p_name=>'COM.EXAMPLE.GAUGE'
,p_display_name=>'Gauge'
);
end;
/
prompt --application/pages/page_00001
begin
wwv_flow_imp_page.create_page(
 p_id=>1
,p_name=>'Home'
,p_alias=>'HOME'
,p_step_title=>'Asset Register'
,p_page_mode=>'NORMAL'
,p_protection_level=>'C'
,p_page_component_map=>'13'
);
wwv_flow_imp_page.create_page_plug(
 p_id=>wwv_flow_imp.id(3000000000000001)
,p_plug_name=>'Welcome'
,p_plug_display_sequence=>10
,p_plug_source=>'<p>Welcome, &APP_USER.</p>'
,p_attribute_01=>'N'
,p_attribute_02=>'HTML'
);
wwv_flow_imp_page.create_page_plug(
 p_id=>wwv_flow_imp.id(3000000000000002)
,p_plug_name=>'Assets by status'
,p_plug_display_sequence=>20
,p_plug_source_type=>'NATIVE_JET_CHART'
);
wwv_flow_imp_page.create_jet_chart(
 p_id=>wwv_flow_imp.id(3000000000000003)
,p_region_id=>wwv_flow_imp.id(3000000000000002)
,p_chart_type=>'bar'
);
wwv_flow_imp_page.create_jet_chart_series(
 p_id=>wwv_flow_imp.id(3000000000000004)
,p_chart_id=>wwv_flow_imp.id(3000000000000003)
,p_data_source_type=>'SQL'
,p_data_source=>'select status, count(*) n from assets group by status'
);
wwv_flow_imp_page.create_page_plug(
 p_id=>wwv_flow_imp.id(3000000000000005)
,p_plug_name=>'Gauge'
,p_plug_display_sequence=>30
,p_plug_source_type=>'PLUGIN_COM.EXAMPLE.GAUGE'
);
end;
/
prompt --application/pages/page_00010
begin
wwv_flow_imp_page.create_page(
 p_id=>10
,p_name=>'Assets'
,p_alias=>'ASSETS'
,p_step_title=>'Assets'
,p_page_mode=>'NORMAL'
,p_protection_level=>'C'
);
wwv_flow_imp_page.create_page_plug(
 p_id=>wwv_flow_imp.id(3000000000000010)
,p_plug_name=>'Assets'
,p_plug_display_sequence=>10
,p_query_type=>'SQL'
,p_plug_source=>wwv_flow_string.join(wwv_flow_t_varchar2(
'select asset_no, name, location, cost',
'  from assets',
' where (:P10_LOCATION is null or location = :P10_LOCATION)',
'   and department = :G_DEPARTMENT'))
,p_plug_source_type=>'NATIVE_IR'
);
wwv_flow_imp_page.create_worksheet(
 p_id=>wwv_flow_imp.id(3000000000000011)
,p_max_row_count=>'1000000'
,p_show_search_bar=>'Y'
);
wwv_flow_imp_page.create_worksheet_column(
 p_id=>wwv_flow_imp.id(3000000000000012)
,p_db_column_name=>'NAME'
,p_display_order=>20
,p_column_type=>'STRING'
,p_display_text_as=>'WITHOUT_MODIFICATION'
);
wwv_flow_imp_page.create_page_plug(
 p_id=>wwv_flow_imp.id(3000000000000013)
,p_plug_name=>'Filters'
,p_plug_display_sequence=>5
);
wwv_flow_imp_page.create_page_item(
 p_id=>wwv_flow_imp.id(3000000000000014)
,p_name=>'P10_LOCATION'
,p_item_sequence=>10
,p_item_plug_id=>wwv_flow_imp.id(3000000000000013)
,p_prompt=>'Location'
,p_display_as=>'NATIVE_SELECT_LIST'
,p_named_lov=>'LOCATIONS'
,p_lov=>'select name d, code r from locations order by 1'
,p_lov_display_null=>'YES'
);
wwv_flow_imp_page.create_page_da_event(
 p_id=>wwv_flow_imp.id(3000000000000015)
,p_name=>'Refresh on location'
,p_event_sequence=>10
,p_triggering_element_type=>'ITEM'
,p_triggering_element=>'P10_LOCATION'
,p_bind_type=>'bind'
,p_bind_event_type=>'change'
);
wwv_flow_imp_page.create_page_da_action(
 p_id=>wwv_flow_imp.id(3000000000000016)
,p_event_id=>wwv_flow_imp.id(3000000000000015)
,p_event_result=>'TRUE'
,p_action_sequence=>10
,p_execute_on_page_init=>'N'
,p_action=>'NATIVE_REFRESH'
,p_affected_elements_type=>'REGION'
,p_affected_region_id=>wwv_flow_imp.id(3000000000000010)
);
wwv_flow_imp_page.create_page_da_action(
 p_id=>wwv_flow_imp.id(3000000000000017)
,p_event_id=>wwv_flow_imp.id(3000000000000015)
,p_event_result=>'TRUE'
,p_action_sequence=>20
,p_action=>'NATIVE_JAVASCRIPT_CODE'
,p_attribute_01=>'apex.message.showPageSuccess("Refreshed");'
);
wwv_flow_imp_page.create_page_button(
 p_id=>wwv_flow_imp.id(3000000000000018)
,p_button_sequence=>10
,p_button_plug_id=>wwv_flow_imp.id(3000000000000010)
,p_button_name=>'CREATE'
,p_button_action=>'REDIRECT_PAGE'
,p_button_template_options=>'#DEFAULT#'
,p_button_is_hot=>'Y'
,p_button_image_alt=>'Create'
,p_button_redirect_url=>'f?p=&APP_ID.:11:&SESSION.::&DEBUG.:11::'
);
end;
/
prompt --application/pages/page_00011
begin
wwv_flow_imp_page.create_page(
 p_id=>11
,p_name=>'Asset'
,p_alias=>'ASSET'
,p_step_title=>'Asset'
,p_page_mode=>'MODAL'
,p_protection_level=>'C'
,p_required_role=>wwv_flow_imp.id(2000000000000040)
);
wwv_flow_imp_page.create_page_plug(
 p_id=>wwv_flow_imp.id(3000000000000020)
,p_plug_name=>'Asset'
,p_plug_display_sequence=>10
,p_query_type=>'TABLE'
,p_query_table=>'ASSETS'
,p_include_rowid_column=>false
,p_is_editable=>true
,p_edit_operations=>'i:u:d'
,p_plug_source_type=>'NATIVE_FORM'
);
wwv_flow_imp_page.create_page_item(
 p_id=>wwv_flow_imp.id(3000000000000021)
,p_name=>'P11_ASSET_NO'
,p_source_data_type=>'VARCHAR2'
,p_is_primary_key=>true
,p_item_sequence=>10
,p_item_plug_id=>wwv_flow_imp.id(3000000000000020)
,p_item_source_plug_id=>wwv_flow_imp.id(3000000000000020)
,p_source=>'ASSET_NO'
,p_source_type=>'REGION_SOURCE_COLUMN'
,p_display_as=>'NATIVE_HIDDEN'
);
wwv_flow_imp_page.create_page_item(
 p_id=>wwv_flow_imp.id(3000000000000022)
,p_name=>'P11_NAME'
,p_item_sequence=>20
,p_item_plug_id=>wwv_flow_imp.id(3000000000000020)
,p_item_source_plug_id=>wwv_flow_imp.id(3000000000000020)
,p_prompt=>'Name'
,p_source=>'NAME'
,p_source_type=>'REGION_SOURCE_COLUMN'
,p_display_as=>'NATIVE_TEXT_FIELD'
,p_cSize=>60
,p_cMaxlength=>200
);
wwv_flow_imp_page.create_page_item(
 p_id=>wwv_flow_imp.id(3000000000000023)
,p_name=>'P11_PURCHASED'
,p_item_sequence=>30
,p_item_plug_id=>wwv_flow_imp.id(3000000000000020)
,p_item_source_plug_id=>wwv_flow_imp.id(3000000000000020)
,p_prompt=>'Purchased'
,p_source=>'PURCHASED'
,p_source_type=>'REGION_SOURCE_COLUMN'
,p_display_as=>'NATIVE_DATE_PICKER_APEX'
,p_item_default=>'return to_char(sysdate, ''DD-MON-YYYY'');'
,p_item_default_type=>'FUNCTION_BODY'
);
wwv_flow_imp_page.create_page_item(
 p_id=>wwv_flow_imp.id(3000000000000024)
,p_name=>'P11_NOTES'
,p_item_sequence=>40
,p_item_plug_id=>wwv_flow_imp.id(3000000000000020)
,p_prompt=>'Notes'
,p_display_as=>'NATIVE_RICH_TEXT_EDITOR'
,p_escape_on_http_output=>'N'
);
wwv_flow_imp_page.create_page_item(
 p_id=>wwv_flow_imp.id(3000000000000025)
,p_name=>'P11_COLOUR'
,p_item_sequence=>50
,p_item_plug_id=>wwv_flow_imp.id(3000000000000020)
,p_prompt=>'Colour'
,p_display_as=>'NATIVE_COLOR_PICKER'
);
wwv_flow_imp_page.create_page_button(
 p_id=>wwv_flow_imp.id(3000000000000026)
,p_button_sequence=>10
,p_button_plug_id=>wwv_flow_imp.id(3000000000000020)
,p_button_name=>'SAVE'
,p_button_action=>'SUBMIT'
,p_button_is_hot=>'Y'
,p_button_image_alt=>'Apply Changes'
,p_database_action=>'UPDATE'
);
wwv_flow_imp_page.create_page_button(
 p_id=>wwv_flow_imp.id(3000000000000027)
,p_button_sequence=>20
,p_button_plug_id=>wwv_flow_imp.id(3000000000000020)
,p_button_name=>'DELETE'
,p_button_action=>'SUBMIT'
,p_button_image_alt=>'Delete'
,p_database_action=>'DELETE'
);
wwv_flow_imp_page.create_page_validation(
 p_id=>wwv_flow_imp.id(3000000000000028)
,p_validation_name=>'Name is required'
,p_validation_sequence=>10
,p_validation=>'P11_NAME'
,p_validation_type=>'ITEM_NOT_NULL'
,p_error_message=>'#LABEL# must have a value.'
,p_associated_item=>wwv_flow_imp.id(3000000000000022)
);
wwv_flow_imp_page.create_page_validation(
 p_id=>wwv_flow_imp.id(3000000000000029)
,p_validation_name=>'Asset number is unique'
,p_validation_sequence=>20
,p_validation=>wwv_flow_string.join(wwv_flow_t_varchar2(
'declare n number;',
'begin',
'  select count(*) into n from assets where asset_no = :P11_ASSET_NO;',
'  return n = 0;',
'end;'))
,p_validation_type=>'FUNC_BODY_RETURN_BOOLEAN'
,p_error_message=>'The asset number is taken.'
);
wwv_flow_imp_page.create_page_process(
 p_id=>wwv_flow_imp.id(3000000000000030)
,p_process_sequence=>10
,p_process_point=>'AFTER_SUBMIT'
,p_region_id=>wwv_flow_imp.id(3000000000000020)
,p_process_type=>'NATIVE_FORM_DML'
,p_process_name=>'Process form Asset'
);
wwv_flow_imp_page.create_page_process(
 p_id=>wwv_flow_imp.id(3000000000000031)
,p_process_sequence=>20
,p_process_point=>'AFTER_SUBMIT'
,p_process_type=>'NATIVE_PLSQL'
,p_process_name=>'Log change'
,p_process_sql_clob=>wwv_flow_string.join(wwv_flow_t_varchar2(
'execute immediate ''insert into asset_log (asset_no, note) values (''''&P11_ASSET_NO.'''', ''''changed'''')'';'))
);
wwv_flow_imp_page.create_page_process(
 p_id=>wwv_flow_imp.id(3000000000000032)
,p_process_sequence=>30
,p_process_point=>'AFTER_SUBMIT'
,p_process_type=>'NATIVE_CLOSE_WINDOW'
,p_process_name=>'Close dialog'
);
end;
/
prompt --application/pages/page_00020
begin
wwv_flow_imp_page.create_page(
 p_id=>20
,p_name=>'Public status'
,p_alias=>'STATUS'
,p_step_title=>'Status'
,p_page_is_public_y_n=>'Y'
,p_javascript_code=>'function hi() { alert(1); }'
);
wwv_flow_imp_page.create_page_plug(
 p_id=>wwv_flow_imp.id(3000000000000040)
,p_plug_name=>'Status'
,p_plug_display_sequence=>10
,p_plug_source_type=>'NATIVE_PLSQL'
,p_plug_source=>'htp.p(''<b>'' || apex_escape.html(:APP_USER) || ''</b>'');'
);
wwv_flow_imp_page.create_page_plug(
 p_id=>wwv_flow_imp.id(3000000000000041)
,p_plug_name=>'Locations map'
,p_plug_display_sequence=>20
,p_plug_source_type=>'NATIVE_MAP_REGION'
);
end;
/
prompt --application/end_environment
begin
wwv_flow_imp.import_end(p_auto_install_sup_obj => nvl(wwv_flow_application_install.get_auto_install_sup_obj, false));
commit;
end;
/
set verify on feedback on define on
prompt  ...done
