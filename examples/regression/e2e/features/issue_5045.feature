@check_issue_5045
Feature: Check that issue 5045 does not reappear

	Scenario: A <For/> row that reads the whole store does not rerun after its own removal
		Given I see the app
		And I can access regression test 5045
		Then I see row-1 has the text one of 2
		And I see row-2 has the text two of 2
		When I click the button remove-1
		And I wait 100ms
		Then I see row-2 has the text two of 1
		And I see stale-reads has the text 0

	Scenario: A row that reads the whole store is not rerun after its removal, once the list has changed
		Given I see the app
		And I can access regression test 5045
		When I click the button add-3
		And I wait 100ms
		Then I see row-3 has the text three of 3
		When I click the button remove-1
		And I wait 100ms
		Then I see row-3 has the text three of 2
		And I see stale-reads has the text 0

	Scenario: A row that reads only itself is not rerun after its removal, once the list has changed
		Given I see the app
		And I can access regression test 5045
		When I select the link own row
		When I click the button add-3
		And I wait 100ms
		Then I see row-3 has the text three
		When I click the button remove-1
		And I wait 100ms
		Then I see row-2 has the text two
		And I see stale-reads has the text 0
